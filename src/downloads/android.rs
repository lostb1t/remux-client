//! The native component "remux.downloads" on Android: Android's DownloadManager
//! (`Downloads.java`), which fetches the files of downloads. An empty view in the shell; its
//! commands start and stop downloads, and how far they are comes back as the event `state`, read
//! once a second on a thread of its own (as for the music). A download it took comes back as
//! `enqueued`, with the DownloadManager's id of it.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use nsh::jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use nsh::jni::JNIEnv;
use nsh::{ComponentContext, Components, NativeComponent};
use serde_json::{json, Value as JsonValue};

/// The name the shell asks for.
pub const NAME: &str = "remux.downloads";
const CLASS: &str = "com/github/remux/nsh/Downloads";

struct Downloads {
    view: GlobalRef,
    /// The class, found once on the UI thread: a thread of Rust's own finds only the system's
    /// classes, not the app's.
    class: GlobalRef,
    context: ComponentContext,
    alive: Arc<AtomicBool>,
}

/// Registers the component.
pub fn register(components: &Components) {
    components.register(NAME, Rc::new(|context: ComponentContext| -> Box<dyn NativeComponent> { Box::new(Downloads::new(context)) }));
}

impl Downloads {
    fn new(context: ComponentContext) -> Self {
        let (view, class) = context
            .with_env(|env| {
                let android = context.android_context();
                let class = env.find_class(CLASS)?;
                env.call_static_method(&class, "init", "(Landroid/content/Context;)V", &[JValue::Object(android.as_obj())])?;
                let dir = env.call_static_method(&class, "dir", "()Ljava/lang/String;", &[])?.l()?;
                let dir: String = env.get_string(&JString::from(dir))?.into();
                super::set_dir(dir);
                let view = env.new_object("android/view/View", "(Landroid/content/Context;)V", &[JValue::Object(android.as_obj())])?;
                Ok((env.new_global_ref(view)?, env.new_global_ref(class)?))
            })
            .expect("the Downloads class is in the app (android/out/classes.dex)");
        let alive = Arc::new(AtomicBool::new(true));
        {
            let (alive, context, class) = (alive.clone(), context.clone(), class.clone());
            std::thread::spawn(move || {
                let mut last = String::new();
                while alive.load(Ordering::Relaxed) {
                    let snapshot = context.with_env(|env| {
                        let state = env.call_static_method(<&JClass>::from(class.as_obj()), "snapshot", "()Ljava/lang/String;", &[])?.l()?;
                        let state: String = env.get_string(&JString::from(state))?.into();
                        Ok(state)
                    });
                    if let Ok(state) = snapshot {
                        if state != last {
                            if let Ok(json) = serde_json::from_str::<JsonValue>(&state) {
                                context.emit("state", json);
                            }
                            last = state;
                        }
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
        }
        Self { view, class, context, alive }
    }
}

impl NativeComponent for Downloads {
    fn view(&self) -> &GlobalRef {
        &self.view
    }

    fn set_prop(&mut self, _env: &mut JNIEnv<'_>, _name: &str, _value: Option<&JsonValue>) {}

    fn command(&mut self, env: &mut JNIEnv<'_>, name: &str, args: &JsonValue) {
        let text = |key: &str| args.get(key).and_then(JsonValue::as_str).unwrap_or_default().to_owned();
        match name {
            "enqueue" => {
                let job = (|| -> nsh::jni::errors::Result<i64> {
                    let url = JObject::from(env.new_string(text("url"))?);
                    let path = JObject::from(env.new_string(text("path"))?);
                    let title = JObject::from(env.new_string(text("title"))?);
                    let description = JObject::from(env.new_string(text("description"))?);
                    let wifi_only = args.get("wifiOnly").and_then(JsonValue::as_bool).unwrap_or(true);
                    env.call_static_method(
                        <&JClass>::from(self.class.as_obj()),
                        "enqueue",
                        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Z)J",
                        &[JValue::Object(&url), JValue::Object(&path), JValue::Object(&title), JValue::Object(&description), JValue::Bool(wifi_only.into())],
                    )?
                    .j()
                })()
                .unwrap_or_else(|error| {
                    log::error!("Downloads.enqueue: {error}");
                    let _ = env.exception_clear();
                    -1
                });
                self.context.emit("enqueued", json!({ "item": text("item"), "job": job }));
            }
            "remove" => {
                let job = args.get("job").and_then(JsonValue::as_i64).unwrap_or(-1);
                if let Err(error) = env.call_static_method(<&JClass>::from(self.class.as_obj()), "remove", "(J)V", &[JValue::Long(job)]) {
                    log::error!("Downloads.remove: {error}");
                    let _ = env.exception_clear();
                }
            }
            _ => {}
        }
    }

    fn destroy(&mut self, _env: &mut JNIEnv<'_>) {
        // The DownloadManager goes on; only the reading stops.
        self.alive.store(false, Ordering::Relaxed);
    }
}
