package dev.harmonia.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private class FakeFocusGateway : AudioFocusGateway {
    var grantNextRequest: Boolean = true
    val activeTokens = linkedSetOf<Long>()
    val requestedTokens = mutableListOf<Long>()
    val abandonedTokens = mutableListOf<Long>()

    override fun requestAudioFocus(focusToken: Long): Boolean {
        requestedTokens += focusToken
        if (!grantNextRequest) {
            return false
        }
        activeTokens += focusToken
        return true
    }

    override fun abandonAudioFocus(focusToken: Long) {
        activeTokens.remove(focusToken)
        abandonedTokens += focusToken
    }
}

private class FakePlayerGateway : MediaPlayerGateway {
    var preparedGen: Long? = null
    var playing: Boolean = false
    var positionMs: Long = 0L
    var currentVolume: Float = 1.0f
    var startCalls: Int = 0
    var pauseCalls: Int = 0
    var releaseCalls: Int = 0
    var seekCalls = mutableListOf<Long>()

    var switchShouldSucceed: Boolean = true
    var commitSwitchShouldSucceed: Boolean = true
    var lastSwitchAttemptId: Long? = null
    var lastSwitchBaseGen: Long? = null
    var lastSwitchUrl: String? = null
    var lastCommittedAttemptId: Long? = null
    var lastCommittedResumePosMs: Long? = null
    var lastCommittedVolume: Float? = null
    var lastCommittedShouldPlay: Boolean? = null
    var cancelPendingSwitchCalls: Int = 0

    override fun prepareStream(gen: Long, streamUrl: String, authToken: String, trackId: String): Boolean {
        preparedGen = gen
        playing = false
        return true
    }

    override fun prepareStreamSwitch(
        attemptId: Long,
        baseGen: Long,
        streamUrl: String,
        authToken: String,
        trackId: String,
    ): Boolean {
        lastSwitchAttemptId = attemptId
        lastSwitchBaseGen = baseGen
        lastSwitchUrl = streamUrl
        return switchShouldSucceed
    }

    override fun commitStreamSwitch(
        attemptId: Long,
        resumePositionMs: Long,
        effectiveVolume: Float,
        shouldPlay: Boolean,
    ): Boolean {
        if (!commitSwitchShouldSucceed) return false
        lastCommittedAttemptId = attemptId
        lastCommittedResumePosMs = resumePositionMs
        lastCommittedVolume = effectiveVolume
        lastCommittedShouldPlay = shouldPlay
        seekCalls += resumePositionMs
        positionMs = resumePositionMs
        currentVolume = effectiveVolume
        playing = shouldPlay
        if (shouldPlay) {
            startCalls++
        }
        return true
    }

    override fun cancelPendingSwitch() {
        cancelPendingSwitchCalls++
    }

    override fun isPlaying(): Boolean = playing
    override fun currentPositionMs(): Long = positionMs

    override fun start(): Boolean {
        startCalls++
        playing = true
        return true
    }

    override fun pause(): Boolean {
        pauseCalls++
        playing = false
        return true
    }

    override fun seekTo(positionMs: Long): Boolean {
        seekCalls += positionMs
        this.positionMs = positionMs
        return true
    }

    override fun setVolume(volume: Float) {
        this.currentVolume = volume
    }

    override fun release() {
        releaseCalls++
        playing = false
        preparedGen = null
    }
}

private class FakeOutputGateway : PlaybackOutputGateway {
    val events = mutableListOf<Pair<String, Long>>()
    val sessionStates = mutableListOf<Pair<PlaybackSessionState, Long>>()
    val notificationStates = mutableListOf<Boolean>()
    var tickerScheduledCount: Int = 0
    var tickerCancelledCount: Int = 0
    var stopServiceGen: Long? = null

    override fun updateNotification(playing: Boolean) {
        notificationStates += playing
    }

    override fun updateMediaSessionState(state: PlaybackSessionState, positionMs: Long) {
        sessionStates += state to positionMs
    }

    override fun emitPlaybackEvent(event: String, positionMs: Long) {
        events += event to positionMs
    }

    override fun scheduleProgressTicker() {
        tickerScheduledCount++
    }

    override fun cancelProgressTicker() {
        tickerCancelledCount++
    }

    override fun stopServiceIfIdle(stopGen: Long) {
        stopServiceGen = stopGen
    }
}

class HarmoniaPlaybackControllerTest {
    private fun harness(): Triple<HarmoniaPlaybackController, FakeFocusGateway, Pair<FakePlayerGateway, FakeOutputGateway>> {
        val focus = FakeFocusGateway()
        val player = FakePlayerGateway()
        val output = FakeOutputGateway()
        val controller = HarmoniaPlaybackController(focus, player, output)
        controller.setMetadataDurationAndVolume(180_000L, 0.8f)
        return Triple(controller, focus, player to output)
    }

    @Test
    fun playPausePlayDoesNotDuplicateFocusRequestsOrLosePlayback() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        assertEquals(1, focus.requestedTokens.size)
        ctrl.onPrepared(1L)
        assertTrue(player.isPlaying())
        assertTrue(ctrl.isPlaying())

        player.positionMs = 12_345L
        ctrl.pausePlayback()
        assertFalse(player.isPlaying())
        assertFalse(ctrl.isPlaying())
        assertEquals("paused" to 12_345L, output.events.last())
        assertEquals(PlaybackSessionState.PAUSED to 12_345L, output.sessionStates.last())
        assertEquals(false, output.notificationStates.last())

        // Resume must reuse the held focus request rather than registering a second competing one.
        ctrl.resumePlayback()
        assertEquals(1, focus.requestedTokens.size)
        assertTrue(focus.abandonedTokens.isEmpty())
        assertTrue(player.isPlaying())
        assertTrue(ctrl.isPlaying())
        assertEquals("playing" to 12_345L, output.events.last())
        assertEquals(PlaybackSessionState.PLAYING to 12_345L, output.sessionStates.last())
        assertEquals(true, output.notificationStates.last())
    }

    @Test
    fun pauseBeforeOnPreparedPreventsAutoStartAndResumeStartsCleanly() {
        val (ctrl, _, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        assertFalse(ctrl.isPlayerPrepared())
        assertTrue(ctrl.shouldPlayWhenPrepared())

        // Pause arrives before MediaPlayer finishes prepareAsync().
        ctrl.pausePlayback()
        assertFalse(ctrl.shouldPlayWhenPrepared())
        assertEquals(0, player.pauseCalls)
        assertEquals("paused" to 0L, output.events.last())
        assertEquals(PlaybackSessionState.PAUSED to 0L, output.sessionStates.last())

        // Preparation finishes later -> must stay paused.
        ctrl.onPrepared(1L)
        assertTrue(ctrl.isPlayerPrepared())
        assertFalse(player.isPlaying())
        assertFalse(ctrl.isPlaying())
        assertEquals(0, player.startCalls)
        assertEquals("paused" to 0L, output.events.last())

        // Resuming after preparation completes starts playback normally.
        ctrl.resumePlayback()
        assertTrue(player.isPlaying())
        assertTrue(ctrl.isPlaying())
        assertEquals(1, player.startCalls)
        assertEquals("playing" to 0L, output.events.last())
    }

    @Test
    fun audioFocusDeniedOnResumeStaysPausedAndNotifiesBridge() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        ctrl.onPrepared(1L)
        val firstToken = focus.requestedTokens.single()

        // Simulate external permanent loss while playback is active, then user tries to resume while denied.
        ctrl.onAudioFocusChange(firstToken, AudioFocusChangeEvent.LOSS)
        assertFalse(ctrl.isAudioFocusHeld())
        assertFalse(player.isPlaying())

        focus.grantNextRequest = false
        player.positionMs = 45_000L
        ctrl.resumePlayback()

        assertFalse(player.isPlaying())
        assertFalse(ctrl.isPlaying())
        assertFalse(ctrl.isAudioFocusHeld())
        assertNull(ctrl.currentFocusToken())
        assertEquals("paused" to 45_000L, output.events.last())
        assertEquals(PlaybackSessionState.PAUSED to 45_000L, output.sessionStates.last())
        assertEquals(false, output.notificationStates.last())
    }

    @Test
    fun permanentAudioFocusLossAbandonsExactRequestAndDoesNotAutoResumeOnGain() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        ctrl.onPrepared(1L)
        val tok = focus.requestedTokens.single()

        player.positionMs = 9_000L
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.LOSS)

        assertFalse(player.isPlaying())
        assertFalse(ctrl.isPlaying())
        assertFalse(ctrl.isAudioFocusHeld())
        assertEquals(listOf(tok), focus.abandonedTokens)
        assertEquals("paused" to 9_000L, output.events.last())

        // A late GAIN delivered to the abandoned token must be ignored completely.
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.GAIN)
        assertFalse(player.isPlaying())
        assertFalse(ctrl.isPlaying())
    }

    @Test
    fun transientFocusLossPausesAndGainResumesOnlyIfUserDidNotManuallyPause() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        ctrl.onPrepared(1L)
        val tok = focus.requestedTokens.single()
        assertTrue(player.isPlaying())

        player.positionMs = 22_000L
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.LOSS_TRANSIENT)
        assertFalse(player.isPlaying())
        assertFalse(ctrl.isAudioFocusHeld())
        // Retain exact focus token so Android can later signal AUDIOFOCUS_GAIN.
        assertTrue(focus.abandonedTokens.isEmpty())
        assertEquals("paused" to 22_000L, output.events.last())

        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.GAIN)
        assertTrue(player.isPlaying())
        assertTrue(ctrl.isAudioFocusHeld())
        assertEquals("playing" to 22_000L, output.events.last())

        // Now manual pause before transient loss must NOT resume on subsequent GAIN.
        ctrl.pausePlayback()
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.LOSS_TRANSIENT)
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.GAIN)
        assertFalse(player.isPlaying())
    }

    @Test
    fun duckingLowersVolumeAndRegainRestoresConfiguredVolumeWithoutResumingPausedPlayback() {
        val (ctrl, focus, io) = harness()
        val (player, _) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        ctrl.onPrepared(1L)
        val tok = focus.requestedTokens.single()
        assertEquals(0.8f, player.currentVolume, 0.0001f)

        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.LOSS_TRANSIENT_CAN_DUCK)
        assertTrue(player.isPlaying())
        assertEquals(0.28f, player.currentVolume, 0.001f)

        // Volume updates made while ducked preserve attenuation until GAIN arrives.
        ctrl.setVolume(0.6f)
        assertEquals(0.21f, player.currentVolume, 0.001f)

        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.GAIN)
        assertEquals(0.6f, player.currentVolume, 0.0001f)

        // Duck -> GAIN while manually paused must restore volume without starting playback.
        ctrl.pausePlayback()
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.LOSS_TRANSIENT_CAN_DUCK)
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.GAIN)
        assertFalse(player.isPlaying())
        assertEquals(0.6f, player.currentVolume, 0.0001f)
    }

    @Test
    fun stopWhileFocusCallbackPendingAbandonsFocusAndIgnoresLateCallback() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        ctrl.onPrepared(1L)
        val tok = focus.requestedTokens.single()
        val eventCountBeforeStop = output.events.size

        ctrl.stopPlayback(2L)
        assertFalse(ctrl.isPlaying())
        assertFalse(ctrl.isAudioFocusHeld())
        assertNull(ctrl.currentFocusToken())
        assertEquals(listOf(tok), focus.abandonedTokens)
        assertEquals(2L, output.stopServiceGen)
        assertEquals(1, player.releaseCalls)

        // Pending focus callback arrives after stop -> must be a total no-op.
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.LOSS_TRANSIENT)
        ctrl.onAudioFocusChange(tok, AudioFocusChangeEvent.GAIN)
        assertFalse(player.isPlaying())
        assertEquals(eventCountBeforeStop, output.events.size)
    }

    @Test
    fun staleCallbacksFromPreviousSessionCannotAlterNewSession() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        // Session 1 acquires token 1, then stops and relinquishes token 1.
        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        val oldFocusToken = focus.requestedTokens.single()
        ctrl.stopPlayback(2L)

        // Session 2 starts and acquires token 2.
        ctrl.startStream(3L, "http://127.0.0.1:8083/api/v1/stream/2", "tok")
        ctrl.onPrepared(3L)
        val newFocusToken = focus.requestedTokens.last()
        assertTrue(newFocusToken != oldFocusToken)
        assertTrue(player.isPlaying())
        val eventsAfterNewStart = output.events.size

        // Delayed callbacks from Session 1 must not pause, stop, complete, or error Session 2.
        ctrl.onAudioFocusChange(oldFocusToken, AudioFocusChangeEvent.LOSS)
        ctrl.onPrepared(1L)
        ctrl.onCompletion(1L)
        ctrl.onError(1L, -1)

        assertTrue(player.isPlaying())
        assertTrue(ctrl.isPlaying())
        assertTrue(ctrl.isAudioFocusHeld())
        assertEquals(newFocusToken, ctrl.currentFocusToken())
        assertEquals(eventsAfterNewStart, output.events.size)
    }

    @Test
    fun pauseThenResumeWhileStillPreparingStartsPlaybackOncePrepared() {
        val (ctrl, _, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8083/api/v1/stream/1", "tok")
        ctrl.pausePlayback()
        assertFalse(ctrl.shouldPlayWhenPrepared())
        assertEquals("paused" to 0L, output.events.last())

        ctrl.resumePlayback()
        assertTrue(ctrl.shouldPlayWhenPrepared())
        // Must not call MediaPlayer.start() before OnPreparedListener fires.
        assertEquals(0, player.startCalls)
        assertFalse(player.isPlaying())

        ctrl.onPrepared(1L)
        assertEquals(1, player.startCalls)
        assertTrue(player.isPlaying())
        assertEquals("playing" to 0L, output.events.last())
    }

    @Test
    fun supersededStopCannotAbortNewerPlaybackSession() {
        val (ctrl, _, io) = harness()
        val (player, output) = io

        ctrl.startStream(3L, "http://127.0.0.1:8083/api/v1/stream/3", "tok")
        ctrl.onPrepared(3L)
        assertTrue(player.isPlaying())

        // Older stop generation from an earlier command must not tear down active session 3.
        ctrl.stopPlayback(2L)
        assertTrue(player.isPlaying())
        assertTrue(ctrl.isPlaying())
        assertNull(output.stopServiceGen)
    }

    @Test
    fun copyImageStreamWithLimitValidatesSizeAndEmptyStreams() {
        val dir = java.nio.file.Files.createTempDirectory("harmonia_img_pick_test").toFile()
        try {
            val validBytes = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)
            val dest = java.io.File(dir, "picked.img")
            val ok = HarmoniaBridge.copyImageStreamWithLimit(
                java.io.ByteArrayInputStream(validBytes),
                dest,
                maxBytes = 1024L
            )
            assertTrue(ok is ImageCopyOutcome.Success)
            assertEquals(validBytes.size.toLong(), dest.length())

            val emptyDest = java.io.File(dir, "empty.img")
            val emptyOut = HarmoniaBridge.copyImageStreamWithLimit(
                java.io.ByteArrayInputStream(ByteArray(0)),
                emptyDest,
                maxBytes = 1024L
            )
            assertTrue(emptyOut is ImageCopyOutcome.Empty)
            assertFalse(emptyDest.exists())

            val tooBigDest = java.io.File(dir, "big.img")
            val bigBytes = ByteArray(1025) { 0x42 }
            val bigOut = HarmoniaBridge.copyImageStreamWithLimit(
                java.io.ByteArrayInputStream(bigBytes),
                tooBigDest,
                maxBytes = 1024L
            )
            assertTrue(bigOut is ImageCopyOutcome.TooLarge)
            assertFalse(tooBigDest.exists())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun contentUriStartsPlaybackAndUnsupportedSchemeErrors() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        ctrl.startStream(10L, "content://com.android.externalstorage.documents/tree/primary/document/song.flac", "")
        assertEquals(1, focus.requestedTokens.size)
        ctrl.onPrepared(10L)
        assertTrue(player.isPlaying())
        assertTrue(ctrl.isPlaying())
        assertEquals("playing" to 0L, output.events.last())

        ctrl.startStream(11L, "ftp://example.com/song.mp3", "")
        assertFalse(ctrl.isPlaying())
        assertEquals("error" to -1L, output.events.last())
    }

    @Test
    fun fileUriStartsLocalPlaybackWithoutAuthToken() {
        val (ctrl, focus, io) = harness()
        val (player, output) = io

        ctrl.startStream(12L, "file:///data/user/0/dev.harmonia.android/files/downloads/files/track_1__original.flac", "")
        assertEquals(1, focus.requestedTokens.size)
        ctrl.onPrepared(12L)
        assertTrue(player.isPlaying())
        assertTrue(ctrl.isPlaying())
        assertEquals("playing" to 0L, output.events.last())
    }

    @Test
    fun mediaDataSourceHandlesZeroReadEofGenerationCancelAndIdempotentClose() {
        var activeGen = 7L
        val fakeData = "HARMONIA_AUDIO_STREAM_DATA".encodeToByteArray()
        var closeCalls = 0
        var readCalls = 0
        val gateway = object : StreamDataSourceGateway {
            override fun readAt(
                sessionId: Long,
                gen: Long,
                position: Long,
                buffer: ByteArray,
                offset: Int,
                size: Int,
            ): Int {
                readCalls++
                val start = position.toInt()
                if (start >= fakeData.size) return -1
                val count = minOf(size, fakeData.size - start)
                System.arraycopy(fakeData, start, buffer, offset, count)
                return count
            }

            override fun getSize(sessionId: Long): Long = fakeData.size.toLong()

            override fun close(sessionId: Long) {
                closeCalls++
            }
        }

        val ds = HarmoniaMediaDataSource(
            sessionId = 42L,
            expectedGen = 7L,
            currentGenProvider = { activeGen },
            gateway = gateway,
        )

        assertEquals(fakeData.size.toLong(), ds.size)

        // size == 0 must return 0 without calling JNI gateway
        val buf = ByteArray(16)
        assertEquals(0, ds.readAt(0L, buf, 0, 0))
        assertEquals(0, readCalls)

        // Normal read with non-zero offset
        val n = ds.readAt(9L, buf, 4, 5)
        assertEquals(5, n)
        assertEquals("AUDIO", buf.copyOfRange(4, 9).decodeToString())

        // position >= totalLen must return -1 (EOF)
        assertEquals(-1, ds.readAt(fakeData.size.toLong(), buf, 0, 4))
        assertEquals(-1, ds.readAt(fakeData.size.toLong() + 100L, buf, 0, 4))

        // Generation mismatch must immediately abort readAt and getSize
        activeGen = 8L
        assertEquals(-1, ds.readAt(0L, buf, 0, 4))
        assertEquals(-1L, ds.size)

        // Idempotent close
        ds.close()
        ds.close()
        assertTrue(ds.isClosed())
        assertEquals(1, closeCalls)
        assertEquals(-1, ds.readAt(0L, buf, 0, 4))
    }

    @Test
    fun networkClassifierHandlesWifiCellularVpnAndOffline() {
        assertEquals(
            "offline",
            HarmoniaNetworkClassifier.classify(false, true, false, false, false),
        )
        assertEquals(
            "wifi",
            HarmoniaNetworkClassifier.classify(true, true, false, false, true),
        )
        assertEquals(
            "cellular",
            HarmoniaNetworkClassifier.classify(true, false, true, false, false),
        )
        assertEquals(
            "ethernet",
            HarmoniaNetworkClassifier.classify(true, false, false, true, false),
        )
        // VPN overlay over Wi-Fi must NOT be classified as cellular
        assertEquals(
            "wifi",
            HarmoniaNetworkClassifier.classify(
                hasInternet = true,
                hasWifi = false,
                hasCellular = false,
                hasEthernet = false,
                hasVpn = true,
                underlyingTransports = listOf("wifi"),
            ),
        )
        // VPN-only with unknown underlying falls back safely to "other" when unmetered,
        // and to "cellular" when active network is metered.
        assertEquals(
            "other",
            HarmoniaNetworkClassifier.classify(true, false, false, false, true, emptyList(), isMetered = false),
        )
        assertEquals(
            "cellular",
            HarmoniaNetworkClassifier.classify(true, false, false, false, true, emptyList(), isMetered = true),
        )
        // VPN overlay over metered cellular with lingering wifi transport must prefer cellular.
        assertEquals(
            "cellular",
            HarmoniaNetworkClassifier.classify(
                hasInternet = true,
                hasWifi = false,
                hasCellular = false,
                hasEthernet = false,
                hasVpn = true,
                underlyingTransports = listOf("wifi", "cellular"),
                isMetered = true,
            ),
        )
    }

    @Test
    fun switchStreamQualityPreservesActiveStateDuringPrepareAndCommitsLivePosition() {
        val focus = FakeFocusGateway()
        val player = FakePlayerGateway()
        val output = FakeOutputGateway()
        val ctrl = HarmoniaPlaybackController(focus, player, output)
        ctrl.setMetadataDurationAndVolume(240_000L, 0.75f)

        ctrl.startStream(1L, "http://127.0.0.1:8080/api/v1/stream/t1", "tok", "t1")
        ctrl.onPrepared(1L)
        player.positionMs = 45_200L

        ctrl.switchStreamQuality(
            attemptId = 10L,
            streamUrl = "http://127.0.0.1:8080/api/v1/stream/t1?quality=mp3_192",
            authToken = "tok",
            trackId = "t1",
        )
        assertEquals(10L, player.lastSwitchAttemptId)
        assertEquals(1L, player.lastSwitchBaseGen)
        assertEquals("http://127.0.0.1:8080/api/v1/stream/t1?quality=mp3_192", player.lastSwitchUrl)
        // Active generation, prepared flag, playing state, and progress ticker MUST stay intact during prepare.
        assertEquals(1L, ctrl.currentGeneration())
        assertTrue(ctrl.isPlayerPrepared())
        assertTrue(ctrl.isPlaying())
        assertTrue(ctrl.hasPendingSwitch())
        assertEquals(45_200L, ctrl.pollProgressTick())

        // Simulate active player advancing 6.6s while candidate prepares on cellular.
        player.positionMs = 51_800L
        ctrl.onSwitchPrepared(10L)

        assertFalse(ctrl.hasPendingSwitch())
        assertEquals(1L, ctrl.currentGeneration())
        assertEquals(10L, player.lastCommittedAttemptId)
        assertEquals(51_800L, player.lastCommittedResumePosMs)
        assertEquals(0.75f, player.lastCommittedVolume ?: 0f, 0.001f)
        assertEquals(true, player.lastCommittedShouldPlay)
        assertTrue(player.seekCalls.contains(51_800L))
        assertTrue(ctrl.isPlaying())
        assertEquals("playing" to 51_800L, output.events.last())
        assertTrue(output.events.contains("quality_switched" to 51_800L))
    }

    @Test
    fun failedQualitySwitchPreservesOldWorkingStreamAndPropagatesErrorCode() {
        val focus = FakeFocusGateway()
        val player = FakePlayerGateway()
        val output = FakeOutputGateway()
        val ctrl = HarmoniaPlaybackController(focus, player, output)

        ctrl.startStream(1L, "http://127.0.0.1:8080/api/v1/stream/t1", "tok", "t1")
        ctrl.onPrepared(1L)
        player.positionMs = 12_000L

        // Case 1: synchronous prepareStreamSwitch failure leaves active gen/playing/ticker untouched
        player.switchShouldSucceed = false
        ctrl.switchStreamQuality(
            attemptId = 20L,
            streamUrl = "http://127.0.0.1:8080/api/v1/stream/t1?quality=mp3_128",
            authToken = "tok",
            trackId = "t1",
        )
        assertTrue(ctrl.isPlaying())
        assertTrue(ctrl.isPlayerPrepared())
        assertFalse(ctrl.hasPendingSwitch())
        assertEquals(1L, ctrl.currentGeneration())
        assertEquals("quality_switch_failed" to -1L, output.events.last())
        assertEquals(12_000L, ctrl.pollProgressTick())

        // Case 2: async onSwitchError with structured error code (-501 / -408) preserves active stream
        player.switchShouldSucceed = true
        ctrl.switchStreamQuality(
            attemptId = 21L,
            streamUrl = "http://127.0.0.1:8080/api/v1/stream/t1?quality=mp3_128",
            authToken = "tok",
            trackId = "t1",
        )
        assertEquals(1L, ctrl.currentGeneration())
        ctrl.onSwitchError(21L, -501L)
        assertTrue(ctrl.isPlaying())
        assertTrue(ctrl.isPlayerPrepared())
        assertFalse(ctrl.hasPendingSwitch())
        assertEquals(1L, ctrl.currentGeneration())
        assertEquals("quality_switch_failed" to -501L, output.events.last())
        assertEquals(12_000L, ctrl.pollProgressTick())

        // Case 3: cancelled switch (-3L) does NOT emit a spurious error toast
        val eventCountBeforeCancel = output.events.size
        ctrl.switchStreamQuality(
            attemptId = 22L,
            streamUrl = "http://127.0.0.1:8080/api/v1/stream/t1?quality=mp3_192",
            authToken = "tok",
            trackId = "t1",
        )
        ctrl.onSwitchError(22L, -3L)
        assertFalse(ctrl.hasPendingSwitch())
        assertEquals(eventCountBeforeCancel, output.events.size)

        // Case 4: refuses switching permanent local file:// download
        ctrl.switchStreamQuality(23L, "file:///data/downloads/t1.flac", "", "t1")
        assertTrue(ctrl.isPlaying())
        assertEquals(1L, ctrl.currentGeneration())
        assertEquals("quality_switch_failed" to -1L, output.events.last())
    }

    @Test
    fun trackChangeClearsPendingSwitchSoNextTrackErrorDoesNotRollbackToOldTrack() {
        val (ctrl, _, io) = harness()
        val (player, output) = io

        ctrl.startStream(1L, "http://127.0.0.1:8080/api/v1/stream/t1", "tok", "t1")
        ctrl.onPrepared(1L)
        ctrl.switchStreamQuality(10L, "http://127.0.0.1:8080/api/v1/stream/t1?quality=mp3_192", "tok", "t1")
        assertTrue(ctrl.hasPendingSwitch())

        // User skips to track 2 while quality switch is still pending.
        val cancelsBefore = player.cancelPendingSwitchCalls
        ctrl.startStream(2L, "http://127.0.0.1:8080/api/v1/stream/t2", "tok", "t2")
        assertFalse(ctrl.hasPendingSwitch())
        assertTrue(player.cancelPendingSwitchCalls > cancelsBefore)

        // Error on track 2 must emit "error" (not "quality_switch_failed" or revert gen to 1).
        ctrl.onError(2L, -404)
        assertEquals(2L, ctrl.currentGeneration())
        assertEquals("error" to -404L, output.events.last())
    }

    @Test
    fun activeMediaDataSourceSurvivesCandidateSwitchAndCancellationWhileIoErrorsThrow() {
        var committedGen = 5L
        var candidateCancelled = false
        val activeBytes = "ACTIVE_FLAC_BYTES".encodeToByteArray()
        val candidateBytes = "CANDIDATE_MP3_DATA".encodeToByteArray()
        var simulateIoErrorOnSession: Long? = null

        val gateway = object : StreamDataSourceGateway {
            override fun readAt(
                sessionId: Long,
                gen: Long,
                position: Long,
                buffer: ByteArray,
                offset: Int,
                size: Int,
            ): Int {
                if (simulateIoErrorOnSession == sessionId) {
                    return HarmoniaMediaDataSource.NATIVE_READ_IO_ERROR
                }
                val src = if (sessionId == 100L) activeBytes else candidateBytes
                val start = position.toInt()
                if (start >= src.size) return -1
                val count = minOf(size, src.size - start)
                System.arraycopy(src, start, buffer, offset, count)
                return count
            }

            override fun getSize(sessionId: Long): Long =
                if (sessionId == 100L) activeBytes.size.toLong() else candidateBytes.size.toLong()

            override fun close(sessionId: Long) {}
        }

        val activeDs = HarmoniaMediaDataSource(
            sessionId = 100L,
            expectedGen = 5L,
            currentGenProvider = { committedGen },
            gateway = gateway,
        )
        val candidateDs = HarmoniaMediaDataSource(
            sessionId = 200L,
            expectedGen = 5L,
            currentGenProvider = { committedGen },
            gateway = gateway,
            cancelledProvider = { candidateCancelled },
        )

        val buf = ByteArray(32)
        // Both active and candidate read cleanly while preparing under the same committedGen.
        assertEquals(6, activeDs.readAt(0L, buf, 0, 6))
        assertEquals("ACTIVE", buf.copyOfRange(0, 6).decodeToString())
        assertEquals(9, candidateDs.readAt(0L, buf, 0, 9))
        assertEquals("CANDIDATE", buf.copyOfRange(0, 9).decodeToString())

        // Cancelling candidate on failure/supersede kills ONLY candidate; active keeps streaming!
        candidateCancelled = true
        assertEquals(-1, candidateDs.readAt(0L, buf, 0, 6))
        assertEquals(-1L, candidateDs.size)
        assertEquals(4, activeDs.readAt(7L, buf, 0, 4))
        assertEquals("FLAC", buf.copyOfRange(0, 4).decodeToString())

        // Native -2 I/O error throws IOException (never mistaken by MediaPlayer for EOF).
        simulateIoErrorOnSession = 100L
        var threwIo = false
        try {
            activeDs.readAt(0L, buf, 0, 4)
        } catch (_: java.io.IOException) {
            threwIo = true
        }
        assertTrue("Expected IOException when nativeStreamReadAt returns -2", threwIo)

        // Once committedGen advances (track skip/stop), activeDs returns -1 cleanly instead of throwing.
        committedGen = 6L
        assertEquals(-1, activeDs.readAt(0L, buf, 0, 4))
    }
}
