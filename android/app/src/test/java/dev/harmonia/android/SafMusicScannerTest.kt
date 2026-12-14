package dev.harmonia.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SafMusicScannerTest {
    @Test
    fun parseTrackAndDiscNumbersHandlesSlashAndWhitespace() {
        assertEquals(3, SafMusicScanner.parseTrackOrDiscNumber("3"))
        assertEquals(4, SafMusicScanner.parseTrackOrDiscNumber("04/12"))
        assertEquals(2, SafMusicScanner.parseTrackOrDiscNumber(" 2 / 3 "))
        assertEquals(0, SafMusicScanner.parseTrackOrDiscNumber(null))
        assertEquals(0, SafMusicScanner.parseTrackOrDiscNumber("abc"))
    }

    @Test
    fun parseYearExtractsFourDigitYear() {
        assertEquals(2021, SafMusicScanner.parseYear("2021"))
        assertEquals(2019, SafMusicScanner.parseYear("2019-08-15"))
        assertEquals(1997, SafMusicScanner.parseYear("Released 1997"))
        assertEquals(0, SafMusicScanner.parseYear(""))
        assertEquals(0, SafMusicScanner.parseYear(null))
    }

    @Test
    fun stripFileExtensionPreservesBaseName() {
        assertEquals("01 - Track", SafMusicScanner.stripFileExtension("01 - Track.flac"))
        assertEquals("my.song.v2", SafMusicScanner.stripFileExtension("my.song.v2.mp3"))
        assertEquals("noext", SafMusicScanner.stripFileExtension("noext"))
    }

    @Test
    fun audioAndCoverDetectionMatchesExpectedTypes() {
        assertTrue(SafMusicScanner.isAudioDocument("track.mp3", "audio/mpeg"))
        assertTrue(SafMusicScanner.isAudioDocument("track.flac", "application/octet-stream"))
        assertTrue(SafMusicScanner.isAudioDocument("track.opus", null))
        assertFalse(SafMusicScanner.isAudioDocument("cover.jpg", "image/jpeg"))
        assertFalse(SafMusicScanner.isAudioDocument("notes.txt", "text/plain"))

        assertTrue(SafMusicScanner.isFolderCoverImage("Cover.JPG", "image/jpeg"))
        assertTrue(SafMusicScanner.isFolderCoverImage("folder.png", "image/png"))
        assertTrue(SafMusicScanner.isFolderCoverImage("front.jpeg", "image/jpeg"))
        assertFalse(SafMusicScanner.isFolderCoverImage("album_art.jpg", "image/jpeg"))
    }

    @Test
    fun sha256HexIsDeterministic() {
        val h1 = SafMusicScanner.computeSha256Hex("emb:Album:Artist")
        val h2 = SafMusicScanner.computeSha256Hex("emb:Album:Artist")
        assertEquals(64, h1.length)
        assertEquals(h1, h2)
    }
}
