//! What the app shows when it started without the server (no connection, the server down) and
//! has downloads: they play from the device; Try again goes back to the app once the server
//! answers. Where they were left is told to the server then (`downloads::sync`).

use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_icon::icon;
use nsh_icon_phosphor::Phosphor;

use crate::ui::{self, tokens::is_wide};

pub fn offline() -> impl IntoElement {
    let trying = signal(false);
    let error = signal(None::<String>);
    let try_again = move || {
        if trying.get_untracked() {
            return;
        }
        trying.set(true);
        error.set(None);
        spawn(async move {
            match crate::hooks::go_online().await {
                Ok(true) => {}
                Ok(false) => error.set(Some("The server answered, but the account is not signed in any more: close Remux and open it again to sign in.".into())),
                Err(why) => error.set(Some(format!("Still can't reach the server: {why}"))),
            }
            trying.set(false);
        });
    };
    let server = crate::session::restore().map(|stored| stored.name).unwrap_or_default();
    view()
        .flex_1()
        .bg(theme().background)
        .child(
            scroll().flex_1().child(
                view()
                    .px(px(if is_wide() { 24.0 } else { 16.0 }))
                    .pt(px(48.0))
                    .pb(px(48.0))
                    .gap_4()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(icon(Phosphor::CloudSlash).size(px(28.0)).text_color(theme().muted_foreground))
                            .child(text("Offline").text_3xl().font_weight(FontWeight::BOLD).text_color(theme().foreground)),
                    )
                    .child(ui::menu_note(format!(
                        "Remux can't reach {}. What you downloaded plays without it; where you leave off is sent to the server once it's back.",
                        if server.is_empty() { "the server".to_owned() } else { server }
                    )))
                    .child(
                        view().flex_row().child(ui::text_button(
                            ui::Variant::Primary,
                            ui::Size::Regular,
                            Phosphor::ArrowClockwise,
                            move || SharedString::from(if trying.get() { "Trying…" } else { "Try again" }),
                            try_again,
                        )),
                    )
                    .child(dynamic(move || match error.get() {
                    Some(message) => ui::menu_note(message).into_element(),
                    None => view().into_element(),
                }))
                    .child(text("Downloads").pt_2().text_xl().font_weight(FontWeight::SEMIBOLD).text_color(theme().foreground))
                    .child(super::downloads::list()),
            ),
        )
        .child(crate::downloads::host())
        .child(crate::pages::player::player_host())
}
