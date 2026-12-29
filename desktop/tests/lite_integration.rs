#![cfg(feature = "lite")]

#[path = "../src/lite_library.rs"]
mod lite_library;

use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harmonia_shared::{search_catalog, Uuid};
use rodio::Source;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harmonia_lite_test_{prefix}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp test dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Writes a valid 16-bit mono PCM WAV file of `duration_ms` milliseconds at 44100 Hz.
fn write_test_wav(path: &Path, duration_ms: u32) {
    let sample_rate: u32 = 44_100;
    let channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let num_samples = (sample_rate as u64 * duration_ms as u64 / 1000) as u32;
    let data_bytes = num_samples * u32::from(channels) * u32::from(bits_per_sample / 8);
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
    let block_align = channels * (bits_per_sample / 8);

    let mut buf = Vec::with_capacity((44 + data_bytes) as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits_per_sample.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    buf.resize((44 + data_bytes) as usize, 0u8);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, buf).unwrap();
}

const MINIMAL_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

#[test]
fn isolated_offline_startup_empty_catalog() {
    let tmp = TempDirGuard::new("startup");
    let data_dir = tmp.path().join("lite_data");
    let catalog = lite_library::load_catalog(&data_dir);
    assert!(catalog.music_dir.is_none());
    assert!(catalog.tracks.is_empty());
    assert!(catalog.albums.is_empty());
    assert!(catalog.artists.is_empty());
    assert_eq!(
        lite_library::art_cache_dir(&data_dir),
        data_dir.join("art_cache")
    );
    assert_eq!(
        lite_library::playlist_art_dir(&data_dir),
        data_dir.join("playlist_art")
    );
}

#[test]
fn recursive_scan_non_destructive_and_artwork_cache() {
    let tmp = TempDirGuard::new("scan");
    let music_dir = tmp.path().join("Music");
    let data_dir = tmp.path().join("LiteData");

    let album_dir = music_dir.join("Artist A").join("Album One");
    let wav_path = album_dir.join("01 Intro.wav");
    write_test_wav(&wav_path, 500);
    let orig_wav_bytes = fs::read(&wav_path).unwrap();

    let cover_path = album_dir.join("cover.png");
    fs::write(&cover_path, MINIMAL_PNG).unwrap();

    // Corrupt MP3 should be counted as an error without crashing.
    let corrupt_mp3 = album_dir.join("02 Corrupt.mp3");
    fs::write(&corrupt_mp3, b"not an mp3").unwrap();

    // Ignored directories should be skipped.
    write_test_wav(&music_dir.join(".hidden").join("skip.wav"), 200);
    write_test_wav(&music_dir.join("$Recycle.Bin").join("skip2.wav"), 200);

    let res1 = lite_library::scan_music_folder(&music_dir, &data_dir, &[]);
    assert_eq!(
        res1.scanned_files, 2,
        "only Album One files should be scanned"
    );
    assert!(res1.error_count >= 1, "corrupt mp3 should record an error");
    assert_eq!(res1.tracks.len(), 2);

    let wav_track = res1
        .tracks
        .iter()
        .find(|t| t.file_format == "wav")
        .expect("wav track present");
    assert!(wav_track.duration_ms >= 450);
    assert!(wav_track.is_available);

    // Non-destructive check: original music files untouched.
    assert_eq!(fs::read(&wav_path).unwrap(), orig_wav_bytes);
    assert!(cover_path.is_file());

    // Artwork cached locally under <data_dir>/art_cache/.
    let cached_art = lite_library::find_cached_artwork(&data_dir, "album", wav_track.album_id);
    assert!(cached_art.is_some(), "folder cover should be cached");

    // Deterministic IDs across rescans.
    let res2 = lite_library::scan_music_folder(&music_dir, &data_dir, &res1.tracks);
    let wav_track2 = res2
        .tracks
        .iter()
        .find(|t| t.file_format == "wav")
        .expect("wav track present on rescan");
    assert_eq!(wav_track.id, wav_track2.id);
    assert_eq!(wav_track.album_id, wav_track2.album_id);

    // Save & reload catalog.json.
    let catalog = res2.into_catalog(&music_dir);
    lite_library::save_catalog(&data_dir, &catalog).unwrap();
    let loaded = lite_library::load_catalog(&data_dir);
    assert_eq!(loaded.tracks.len(), 2);
    assert_eq!(
        loaded.music_dir.as_deref(),
        Some(music_dir.to_string_lossy().as_ref())
    );
}

#[test]
fn missing_dir_handled_gracefully() {
    let tmp = TempDirGuard::new("missing");
    let missing = tmp.path().join("does_not_exist");
    let data_dir = tmp.path().join("LiteData");
    let res = lite_library::scan_music_folder(&missing, &data_dir, &[]);
    assert!(res.tracks.is_empty());
    assert!(res.error_count > 0);
}

#[test]
fn local_search_and_playlist_persistence() {
    let tmp = TempDirGuard::new("playlists");
    let music_dir = tmp.path().join("Music");
    let data_dir = tmp.path().join("LiteData");

    let wav1 = music_dir.join("Aurora").join("Sunrise.wav");
    let wav2 = music_dir.join("Boreal").join("Midnight.wav");
    write_test_wav(&wav1, 300);
    write_test_wav(&wav2, 300);

    let catalog =
        lite_library::scan_music_folder(&music_dir, &data_dir, &[]).into_catalog(&music_dir);
    assert_eq!(catalog.tracks.len(), 2);

    // Search catalog locally.
    let search_res = search_catalog(
        &catalog.artists,
        &catalog.albums,
        &catalog.tracks,
        "Sunrise",
    );
    assert_eq!(search_res.tracks.len(), 1);
    assert_eq!(search_res.tracks[0].title, "Sunrise");

    // Playlist CRUD + artwork + restart persistence.
    let mut store = lite_library::load_playlists(&data_dir);
    let pl = lite_library::create_playlist(&mut store, "Roadtrip", Some("Offline mix".into()));
    lite_library::rename_playlist(&mut store, pl.id, "Roadtrip 2", None).unwrap();

    let t1 = catalog.tracks[0].id;
    let t2 = catalog.tracks[1].id;
    let e1 = lite_library::add_track(&mut store, pl.id, t1, &catalog).unwrap();
    let e2 = lite_library::add_track(&mut store, pl.id, t2, &catalog).unwrap();
    lite_library::reorder_tracks(&mut store, pl.id, &[e2.id, e1.id]).unwrap();
    lite_library::set_artwork(&mut store, &data_dir, pl.id, MINIMAL_PNG, "image/png").unwrap();
    lite_library::save_playlists(&data_dir, &store).unwrap();

    // Reload from disk (simulating app restart).
    let reloaded = lite_library::load_playlists(&data_dir);
    let detail = lite_library::resolve_playlist_detail(&reloaded, pl.id, &catalog).unwrap();
    assert_eq!(detail.playlist.name, "Roadtrip 2");
    assert!(detail.playlist.has_artwork);
    assert_eq!(detail.tracks.len(), 2);
    assert_eq!(detail.tracks[0].track_id, Some(t2));
    assert_eq!(detail.tracks[1].track_id, Some(t1));
    assert!(detail.tracks[0].is_available);

    // Remove track and delete playlist.
    let mut reloaded_mut = reloaded;
    lite_library::remove_track(&mut reloaded_mut, pl.id, e2.id).unwrap();
    let detail_after =
        lite_library::resolve_playlist_detail(&reloaded_mut, pl.id, &catalog).unwrap();
    assert_eq!(detail_after.tracks.len(), 1);

    lite_library::delete_playlist(&mut reloaded_mut, &data_dir, pl.id).unwrap();
    assert!(lite_library::resolve_playlist_detail(&reloaded_mut, pl.id, &catalog).is_none());
    assert!(!lite_library::playlist_art_dir(&data_dir)
        .join(format!("{}.png", pl.id))
        .exists());
}

#[test]
fn recently_played_persistence_and_dedupe() {
    let tmp = TempDirGuard::new("recents");
    let data_dir = tmp.path().join("LiteData");
    let id1 = Uuid::new_v4();
    let id2 = Uuid::new_v4();
    let id3 = Uuid::new_v4();

    lite_library::record_recently_played(&data_dir, id1, 2).unwrap();
    lite_library::record_recently_played(&data_dir, id2, 2).unwrap();
    lite_library::record_recently_played(&data_dir, id1, 2).unwrap();
    let list = lite_library::record_recently_played(&data_dir, id3, 2).unwrap();
    assert_eq!(list, vec![id3, id1]);

    let loaded = lite_library::load_recently_played(&data_dir);
    assert_eq!(loaded, vec![id3, id1]);
}

#[test]
fn direct_local_file_seekable_playback() {
    let tmp = TempDirGuard::new("playback");
    let wav_path = tmp.path().join("seek_test.wav");
    write_test_wav(&wav_path, 1000);

    let file = fs::File::open(&wav_path).expect("open local wav");
    let mut decoder = rodio::Decoder::try_from(BufReader::new(file)).expect("decode local wav");
    assert!(decoder.total_duration().is_some());
    decoder
        .try_seek(Duration::from_millis(250))
        .expect("seek local wav");
}
