//! What is downloaded to the device (`downloads`): a row for each, with how far it is while it
//! comes; a press plays it from the device, the bin takes it away. A page over Media, and what the
//! app shows when it starts without the server (`offline`).

use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_icon_phosphor::Phosphor;
use uuid::Uuid;

use crate::components::page_header;
use crate::downloads::{self, State};
use crate::media::{Media, MediaType};
use crate::ui::{self, tokens::is_wide};

/// The page over Media.
pub fn downloads() -> AnyElement {
    crate::stack::page(
        view().flex_1().bg(theme().background).child(
            scroll().flex_1().child(
                view()
                    .px(px(if is_wide() { 24.0 } else { 16.0 }))
                    .pb(crate::ui::tokens::bottom_room(140.0))
                    .gap_4()
                    .child(page_header("Downloads", true))
                    .child(list()),
            ),
        ),
    )
}

/// What a download is called in the list: an episode with its show and number.
fn name(media: &Media) -> String {
    match (&media.media_type, &media.series_name, media.season_number, media.index_number) {
        (MediaType::Episode, Some(show), Some(season), Some(episode)) => format!("{show} · S{season}E{episode} · {}", media.title),
        _ => media.title.clone(),
    }
}

/// The downloads, newest first, and the space they take.
pub fn list() -> impl IntoElement {
    // Made again when one comes or goes; how far each is changes its row only.
    let ids = computed(|| downloads::all().into_iter().map(|download| download.id).collect::<Vec<Uuid>>());
    view().gap_3().child(dynamic(move || {
        let ids = ids.get();
        if ids.is_empty() {
            return ui::empty("Nothing downloaded yet. Download a film or an episode from its menu (⋯), and watch it here without a connection.").into_element();
        }
        untracked(|| {
            // The remote on the first row as the page opens, and again when one was taken away
            // (the row that had it is gone). Not before the page shows: a view not shown takes none.
            let first = element_ref();
            if crate::ui::tokens::keys_now() {
                set_timeout(std::time::Duration::from_millis(300), move || first.focus());
            }
            let rows: Vec<AnyElement> = ids.into_iter().enumerate().filter_map(|(at, id)| row(id, if at == 0 { first } else { element_ref() })).collect();
            view()
                .gap_3()
                .child(ui::menu_note(move || {
                    let all = downloads::all();
                    let bytes: u64 = all.iter().filter(|download| download.state == State::Done).map(|download| download.total.max(download.bytes)).sum();
                    SharedString::from(format!("{} on this device · {}", all.len(), downloads::size(bytes)))
                }))
                .child(ui::menu_group(rows))
                .into_element()
        })
    }))
}

fn row(id: Uuid, me: ElementRef) -> Option<AnyElement> {
    let download = downloads::of(id)?;
    let media = download.media()?;
    let title = name(&media);
    let bin = element_ref();
    Some(ui::item_row(
        download.picture.clone(),
        title.clone(),
        move || SharedString::from(downloads::of(id).map(|download| download.status()).unwrap_or_default()),
        move || downloads::of(id).and_then(|download| download.fraction()),
        move || {
            if downloads::playable(id).is_some() {
                crate::pages::player::play(media.clone());
            }
        },
        ui::icon_button(ui::Size::Regular, Phosphor::Trash, format!("Remove {title}"), move || downloads::remove(id))
            .element_ref(&bin)
            .focus_visible(ui::row_focused)
            .into_element(),
        bin,
        me,
    ))
}
