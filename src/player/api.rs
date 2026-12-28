use anyhow::Result;
use remux_sdks::Endpoint;
use uuid::Uuid;

use crate::media::Media;
use crate::sdks::{
    GetEpisodes, GetItemsQuery, ItemFields, MediaSegmentDto, QueryResult,
};
use crate::server::JellyfinServer;

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    Start,
    Progress,
    Stopped,
}

/// `GET /MediaSegments/{id}`: the intro, credits and so on of an item.
#[derive(Clone)]
pub struct GetMediaSegments {
    pub item_id: Uuid,
}

impl Endpoint for GetMediaSegments {
    type Output = QueryResult<MediaSegmentDto>;

    fn path(&self) -> String {
        format!("/mediasegments/{}", self.item_id)
    }
}

/// The episode a show's Play plays: its next one (the server's Next Up, which is the first for a
/// show not started), else, with all of it seen, its first.
pub async fn series_episode(server: &JellyfinServer, series: &Media) -> Result<Option<Media>> {
    if let Some(next) = server.nextup(series).await?.into_iter().next() {
        return Ok(Some(next));
    }
    let res = server
        .api()
        .execute(GetEpisodes {
            series_id: series.id,
            query: GetItemsQuery { user_id: Some(server.user_id()), limit: Some(100), ..Default::default() },
        })
        .await?;
    let episodes: Vec<Media> = res.items.into_iter().filter_map(|item| Media::try_from(item).ok()).collect();
    Ok(select_regular_episode(episodes))
}

fn select_regular_episode(episodes: Vec<Media>) -> Option<Media> {
    episodes
        .iter()
        .find(|episode| episode.season_number.is_none_or(|season| season > 0))
        .cloned()
        .or_else(|| episodes.into_iter().next())
}

/// The episode after this one, when this is an episode of a show.
pub async fn next_episode(server: &JellyfinServer, episode: &Media) -> Result<Option<Media>> {
    let Some(series_id) = episode.series_id else {
        return Ok(None);
    };
    let res = server
        .api()
        .execute(GetEpisodes {
            series_id,
            query: GetItemsQuery {
                user_id: Some(server.user_id()),
                start_item_id: Some(episode.id),
                limit: Some(2),
                fields: Some(vec![
                    ItemFields::ProviderIds,
                    ItemFields::Genres,
                    ItemFields::Overview,
                    ItemFields::MediaSources,
                ]),
                ..Default::default()
            },
        })
        .await?;
    // The list starts with the episode itself.
    Ok(res
        .items
        .into_iter()
        .find(|item| item.id != episode.id)
        .map(Media::try_from)
        .transpose()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(name: &str, season: Option<u32>, index: u32) -> Media {
        let mut obj = serde_json::json!({
            "Id": Uuid::new_v4(),
            "Name": name,
            "Type": "Episode",
            "IndexNumber": index,
        });
        if let Some(s) = season {
            obj["ParentIndexNumber"] = serde_json::json!(s);
        }
        let dto: crate::sdks::BaseItemDto = serde_json::from_value(obj).unwrap();
        Media::try_from(dto).unwrap()
    }

    #[test]
    fn regular_episode_selector_prefers_season_gt_zero_over_specials() {
        let special = episode("Special 1", Some(0), 1);
        let s1e1 = episode("Pilot", Some(1), 1);
        let picked = select_regular_episode(vec![special.clone(), s1e1.clone()]).unwrap();
        assert_eq!(picked.id, s1e1.id, "should pick regular season 1 episode over season 0 special");

        // Falls back to special if only specials exist.
        let only_special = select_regular_episode(vec![special.clone()]).unwrap();
        assert_eq!(only_special.id, special.id);
    }
}
