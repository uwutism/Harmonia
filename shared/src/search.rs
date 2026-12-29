#[path = "search_core.rs"]
pub mod core;
pub use self::core::*;

use crate::models::{Album, Artist, BestSearchResult, SearchResponse, Track};
use std::collections::HashMap;
use uuid::Uuid;

/// High-level catalog search returning structured `SearchResponse` for Desktop, Android, and tests.
pub fn search_catalog(
    artists: &[Artist],
    albums: &[Album],
    tracks: &[Track],
    query: &str,
) -> SearchResponse {
    let q_clean = query.trim();
    if q_clean.is_empty() {
        return SearchResponse {
            query: String::new(),
            best: None,
            artists: Vec::new(),
            albums: Vec::new(),
            tracks: Vec::new(),
        };
    }

    let ar_views: Vec<SearchArtistView<'_>> = artists
        .iter()
        .map(|a| SearchArtistView {
            id: a.id,
            name: &a.name,
            sort_name: a.sort_name.as_deref(),
        })
        .collect();
    let al_views: Vec<SearchAlbumView<'_>> = albums
        .iter()
        .map(|a| SearchAlbumView {
            id: a.id,
            title: &a.title,
            album_artist_id: a.album_artist_id,
            year: a.year,
        })
        .collect();
    let tr_views: Vec<SearchTrackView<'_>> = tracks
        .iter()
        .map(|t| SearchTrackView {
            id: t.id,
            title: &t.title,
            album_id: t.album_id,
            artist_ids: &t.artist_ids,
            track_number: t.track_number,
            disc_number: t.disc_number,
        })
        .collect();

    let ranked = search_catalog_views(&ar_views, &al_views, &tr_views, q_clean);

    let artist_map: HashMap<Uuid, &Artist> = artists.iter().map(|a| (a.id, a)).collect();
    let album_map: HashMap<Uuid, &Album> = albums.iter().map(|a| (a.id, a)).collect();
    let track_map: HashMap<Uuid, &Track> = tracks.iter().map(|t| (t.id, t)).collect();

    let best = ranked.best.and_then(|b| match b {
        BestMatchRef::Artist(id) => artist_map
            .get(&id)
            .map(|a| BestSearchResult::Artist((*a).clone())),
        BestMatchRef::Album(id) => album_map
            .get(&id)
            .map(|a| BestSearchResult::Album((*a).clone())),
        BestMatchRef::Track(id) => track_map
            .get(&id)
            .map(|t| BestSearchResult::Track((*t).clone())),
    });

    SearchResponse {
        query: q_clean.to_string(),
        best,
        artists: ranked
            .artist_ids
            .iter()
            .filter_map(|id| artist_map.get(id).map(|a| (*a).clone()))
            .collect(),
        albums: ranked
            .album_ids
            .iter()
            .filter_map(|id| album_map.get(id).map(|a| (*a).clone()))
            .collect(),
        tracks: ranked
            .track_ids
            .iter()
            .filter_map(|id| track_map.get(id).map(|t| (*t).clone()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_artist(n: u128, name: &str) -> Artist {
        Artist {
            id: Uuid::from_u128(n),
            name: name.to_string(),
            sort_name: Some(name.to_string()),
            biography: None,
            image_path: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn mk_album(n: u128, title: &str, artist_id: Option<Uuid>, year: Option<i32>) -> Album {
        Album {
            id: Uuid::from_u128(n),
            title: title.to_string(),
            release_date: year.map(|y| y.to_string()),
            year,
            album_artist_id: artist_id,
            cover_path: None,
            description: None,
            album_type: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn mk_track(n: u128, title: &str, album_id: Uuid, artist_ids: Vec<Uuid>, num: i32) -> Track {
        Track {
            id: Uuid::from_u128(n),
            title: title.to_string(),
            duration_ms: 180_000,
            track_number: num,
            disc_number: 1,
            album_id,
            file_path: format!("/m/{n}.flac"),
            file_format: "flac".to_string(),
            file_size: 1000,
            bitrate: None,
            sample_rate: Some(44_100),
            channels: Some(2),
            created_at: String::new(),
            updated_at: String::new(),
            artist_ids,
            artist_credits: Vec::new(),
            is_available: true,
        }
    }

    #[test]
    fn entity_aware_search_distinguishes_artist_album_and_track_best_results() {
        let a_kino = mk_artist(1, "Кино");
        let a_guest = mk_artist(2, "Guest Artist");
        let alb_blood = mk_album(10, "Группа крови", Some(a_kino.id), Some(1988));
        let alb_self = mk_album(11, "Последний герой", Some(a_kino.id), Some(1989));
        let tr_title_album = mk_track(100, "Группа крови", alb_blood.id, vec![a_kino.id], 1);
        let tr_second = mk_track(
            101,
            "Закрой за мной дверь",
            alb_blood.id,
            vec![a_kino.id],
            2,
        );
        let tr_feat = mk_track(
            102,
            "Кино и время (feat. Guest Artist)",
            alb_self.id,
            vec![a_kino.id, a_guest.id],
            1,
        );

        let artists = vec![a_kino.clone(), a_guest.clone()];
        let albums = vec![alb_blood.clone(), alb_self.clone()];
        let tracks = vec![tr_title_album.clone(), tr_second.clone(), tr_feat.clone()];

        // 1. Searching artist picks Artist even though track starts with artist's name
        //    and album contains weak substring match
        let r_artist = search_catalog(&artists, &albums, &tracks, "  КИНО ");
        assert!(
            matches!(r_artist.best, Some(BestSearchResult::Artist(ref a)) if a.id == a_kino.id)
        );
        assert_eq!(r_artist.albums.len(), 2);
        assert_eq!(r_artist.tracks.len(), 3);

        // 1b. Exact artist match beats prefix/weak track match even if query words overlap
        let a_stars = mk_artist(3, "Nocturne");
        let alb_other = mk_album(12, "Midnight Sun", Some(a_guest.id), Some(2020));
        let tr_partial = mk_track(103, "Nocturne in Blue", alb_other.id, vec![a_guest.id], 1);
        let r_exact_artist_over_prefix_track = search_catalog(
            &[a_stars.clone(), a_guest.clone()],
            &[alb_other],
            &[tr_partial],
            "nocturne",
        );
        assert!(matches!(
            r_exact_artist_over_prefix_track.best,
            Some(BestSearchResult::Artist(ref a)) if a.id == a_stars.id
        ));

        // 2. Searching album picks Album even though title track has identical name,
        // and keeps all tracks belonging to that album!
        let r_album = search_catalog(&artists, &albums, &tracks, "группа крови");
        assert!(
            matches!(r_album.best, Some(BestSearchResult::Album(ref al)) if al.id == alb_blood.id)
        );
        assert_eq!(r_album.tracks[0].id, tr_title_album.id);
        assert!(r_album.tracks.iter().any(|t| t.id == tr_second.id));

        // 3. Searching specific track picks Track as Best Result
        let r_track = search_catalog(&artists, &albums, &tracks, "Закрой за мной дверь");
        assert!(
            matches!(r_track.best, Some(BestSearchResult::Track(ref t)) if t.id == tr_second.id)
        );

        // 4. Empty & no-match queries
        assert!(search_catalog(&artists, &albums, &tracks, "   ")
            .best
            .is_none());
        let r_none = search_catalog(&artists, &albums, &tracks, "zzzznonexistent");
        assert!(r_none.best.is_none());
        assert!(r_none.tracks.is_empty());
    }

    #[test]
    fn search_handles_punctuation_diacritics_featuring_and_shared_names() {
        let a1 = mk_artist(1, "Beyoncé");
        let a2 = mk_artist(2, "AC/DC");
        let a3 = mk_artist(3, "Another Band");
        let alb1 = mk_album(10, "Echoes", Some(a1.id), Some(2016));
        let alb2 = mk_album(11, "Echoes", Some(a3.id), Some(2020));
        let tr1 = mk_track(100, "Halo", alb1.id, vec![a1.id], 1);
        let tr2 = mk_track(101, "Halo", alb2.id, vec![a3.id], 1);
        let tr3 = mk_track(102, "Thunderstruck", alb2.id, vec![a2.id, a1.id], 2);

        let artists = vec![a1.clone(), a2.clone(), a3.clone()];
        let albums = vec![alb1, alb2];
        let tracks = vec![tr1, tr2, tr3];

        // Diacritics & whitespace
        let r_dia = search_catalog(&artists, &albums, &tracks, "  beyonce ");
        assert!(matches!(r_dia.best, Some(BestSearchResult::Artist(ref a)) if a.id == a1.id));

        // Punctuation stripped
        let r_punct = search_catalog(&artists, &albums, &tracks, "acdc");
        assert!(matches!(r_punct.best, Some(BestSearchResult::Artist(ref a)) if a.id == a2.id));

        // Shared album name returns both albums cleanly
        let r_shared_alb = search_catalog(&artists, &albums, &tracks, "echoes");
        assert_eq!(r_shared_alb.albums.len(), 2);

        // Shared track title across different artists returns both tracks cleanly
        let r_shared_tr = search_catalog(&artists, &albums, &tracks, "halo");
        assert_eq!(r_shared_tr.tracks.len(), 2);
    }
}
