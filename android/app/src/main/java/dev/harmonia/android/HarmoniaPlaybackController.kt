package dev.harmonia.android

/**
 * Pure Kotlin state machine coordinating MediaPlayer preparation, playback controls,
 * and Android AudioFocus lifecycle on the serialized worker thread.
 */
internal enum class AudioFocusChangeEvent {
    GAIN,
    LOSS,
    LOSS_TRANSIENT,
    LOSS_TRANSIENT_CAN_DUCK,
}

internal enum class PlaybackSessionState {
    PLAYING,
    PAUSED,
    STOPPED,
}

internal interface AudioFocusGateway {
    fun requestAudioFocus(focusToken: Long): Boolean
    fun abandonAudioFocus(focusToken: Long)
}

internal interface MediaPlayerGateway {
    fun prepareStream(gen: Long, streamUrl: String, authToken: String, trackId: String = ""): Boolean
    fun prepareStreamSwitch(
        attemptId: Long,
        baseGen: Long,
        streamUrl: String,
        authToken: String,
        trackId: String = "",
    ): Boolean = false
    fun commitStreamSwitch(
        attemptId: Long,
        resumePositionMs: Long,
        effectiveVolume: Float,
        shouldPlay: Boolean,
    ): Boolean = false
    fun cancelPendingSwitch() {}
    fun isPlaying(): Boolean
    fun currentPositionMs(): Long
    fun start(): Boolean
    fun pause(): Boolean
    fun seekTo(positionMs: Long): Boolean
    fun setVolume(volume: Float)
    fun release()
}

internal interface PlaybackOutputGateway {
    fun updateNotification(playing: Boolean)
    fun updateMediaSessionState(state: PlaybackSessionState, positionMs: Long)
    fun emitPlaybackEvent(event: String, positionMs: Long)
    fun scheduleProgressTicker()
    fun cancelProgressTicker()
    fun stopServiceIfIdle(stopGen: Long)
}

internal class HarmoniaPlaybackController(
    private val focusGateway: AudioFocusGateway,
    private val playerGateway: MediaPlayerGateway,
    private val outputGateway: PlaybackOutputGateway,
) {
    private var activeGen: Long = 0L
    private var hasActivePlayer: Boolean = false
    private var isPrepared: Boolean = false
    private var playWhenPrepared: Boolean = false
    private var isPlayingNow: Boolean = false
    private var pausedByTransientFocusLoss: Boolean = false
    private var isDucked: Boolean = false
    private var currentVolume: Float = 0.9f
    private var currentDurationMs: Long = 0L
    private var pendingSeekMs: Long? = null
    private var pendingSwitchAttemptId: Long? = null
    private var pendingSwitchFallbackPosMs: Long = 0L

    private var nextFocusToken: Long = 1L
    private var activeFocusToken: Long? = null
    private var hasAudioFocus: Boolean = false

    fun currentGeneration(): Long = activeGen
    fun hasPendingSwitch(): Boolean = pendingSwitchAttemptId != null
    fun isPlaying(): Boolean = isPlayingNow
    fun isPlayerPrepared(): Boolean = isPrepared
    fun shouldPlayWhenPrepared(): Boolean = playWhenPrepared
    fun isAudioFocusHeld(): Boolean = hasAudioFocus
    fun currentFocusToken(): Long? = activeFocusToken

    fun setMetadataDurationAndVolume(durationMs: Long, volume: Float) {
        currentDurationMs = durationMs.coerceAtLeast(0L)
        currentVolume = volume.coerceIn(0f, 1f)
    }

    fun startStream(gen: Long, streamUrl: String, authToken: String, trackId: String = "") {
        val isHttp = streamUrl.startsWith("http://", ignoreCase = true) ||
            streamUrl.startsWith("https://", ignoreCase = true)
        val isContent = streamUrl.startsWith("content://", ignoreCase = true)
        val isFile = streamUrl.startsWith("file://", ignoreCase = true)
        if (!isHttp && !isContent && !isFile) {
            stopAndAbandonInternal(newGen = gen, emitStopped = false)
            outputGateway.emitPlaybackEvent("error", -1L)
            return
        }

        outputGateway.cancelProgressTicker()
        clearPendingSwitchInternal(cancelGateway = true)
        releasePlayerOnly()

        activeGen = gen
        isPrepared = false
        playWhenPrepared = true
        isPlayingNow = false
        pausedByTransientFocusLoss = false
        isDucked = false
        pendingSeekMs = null

        if (!ensureAudioFocus()) {
            playWhenPrepared = false
            hasActivePlayer = false
            outputGateway.updateNotification(false)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, 0L)
            outputGateway.emitPlaybackEvent("error", 0L)
            return
        }

        hasActivePlayer = true
        outputGateway.updateNotification(true)
        if (!playerGateway.prepareStream(gen, streamUrl, authToken, trackId)) {
            hasActivePlayer = false
            playWhenPrepared = false
            abandonActiveFocus()
            outputGateway.updateNotification(false)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, 0L)
            outputGateway.emitPlaybackEvent("error", 0L)
        }
    }

    fun switchStreamQuality(
        attemptId: Long,
        streamUrl: String,
        authToken: String,
        trackId: String = "",
        fallbackPositionMs: Long = 0L,
    ) {
        if (!hasActivePlayer) {
            outputGateway.emitPlaybackEvent("quality_switch_failed", -1L)
            return
        }
        val isHttp = streamUrl.startsWith("http://", ignoreCase = true) ||
            streamUrl.startsWith("https://", ignoreCase = true)
        if (!isHttp) {
            outputGateway.emitPlaybackEvent("quality_switch_failed", -1L)
            return
        }

        // Cancel any previously in-flight candidate without disturbing the active stream.
        playerGateway.cancelPendingSwitch()
        pendingSwitchAttemptId = attemptId
        pendingSwitchFallbackPosMs = fallbackPositionMs.coerceAtLeast(0L)

        // Do NOT mutate activeGen, isPrepared, isPlayingNow, or progressTicker here:
        // the active MediaPlayer + HarmoniaMediaDataSource must keep playing undisturbed
        // until the replacement candidate finishes preparing and commits atomically.
        if (!playerGateway.prepareStreamSwitch(attemptId, activeGen, streamUrl, authToken, trackId)) {
            pendingSwitchAttemptId = null
            pendingSwitchFallbackPosMs = 0L
            outputGateway.emitPlaybackEvent("quality_switch_failed", -1L)
        }
    }

    fun onSwitchPrepared(attemptId: Long) {
        if (pendingSwitchAttemptId != attemptId || !hasActivePlayer) {
            return
        }
        pendingSwitchAttemptId = null
        val fallbackPos = pendingSwitchFallbackPosMs
        pendingSwitchFallbackPosMs = 0L

        val resumePos = if (isPrepared) {
            safeCurrentPosition().coerceAtLeast(0L)
        } else {
            (pendingSeekMs ?: fallbackPos).coerceAtLeast(0L)
        }
        val shouldPlay = (isPlayingNow || (!isPrepared && playWhenPrepared)) && hasAudioFocus

        if (!playerGateway.commitStreamSwitch(attemptId, resumePos, effectiveVolume(), shouldPlay)) {
            outputGateway.emitPlaybackEvent("quality_switch_failed", -1L)
            return
        }

        isPrepared = true
        pendingSeekMs = null
        val pos = safeCurrentPosition().let { if (it == 0L && resumePos > 0L) resumePos else it }
        if (shouldPlay) {
            isPlayingNow = true
            playWhenPrepared = true
            outputGateway.updateNotification(true)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PLAYING, pos)
            outputGateway.emitPlaybackEvent("quality_switched", pos)
            outputGateway.emitPlaybackEvent("playing", pos)
            outputGateway.cancelProgressTicker()
            outputGateway.scheduleProgressTicker()
        } else {
            isPlayingNow = false
            outputGateway.cancelProgressTicker()
            outputGateway.updateNotification(false)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, pos)
            outputGateway.emitPlaybackEvent("quality_switched", pos)
            outputGateway.emitPlaybackEvent("paused", pos)
        }
    }

    fun onSwitchError(attemptId: Long, errorCode: Long = -1L) {
        if (pendingSwitchAttemptId != attemptId) {
            return
        }
        pendingSwitchAttemptId = null
        pendingSwitchFallbackPosMs = 0L
        if (errorCode == -3L) {
            // Cancelled or superseded by a newer switch/track/stop: no user error toast.
            return
        }
        outputGateway.emitPlaybackEvent("quality_switch_failed", errorCode)
    }

    fun onPrepared(gen: Long) {
        if (gen != activeGen || !hasActivePlayer) {
            return
        }
        isPrepared = true
        applyEffectiveVolume()

        val queuedSeek = pendingSeekMs
        pendingSeekMs = null
        if (queuedSeek != null) {
            playerGateway.seekTo(queuedSeek.coerceAtLeast(0L))
        }

        val pos = safeCurrentPosition()
        if (playWhenPrepared && hasAudioFocus) {
            if (playerGateway.start()) {
                isPlayingNow = true
                outputGateway.updateNotification(true)
                outputGateway.updateMediaSessionState(PlaybackSessionState.PLAYING, pos)
                outputGateway.emitPlaybackEvent("playing", pos)
                outputGateway.cancelProgressTicker()
                outputGateway.scheduleProgressTicker()
            } else {
                isPlayingNow = false
                playWhenPrepared = false
                outputGateway.updateNotification(false)
                outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, pos)
                outputGateway.emitPlaybackEvent("paused", pos)
            }
        } else {
            isPlayingNow = false
            outputGateway.cancelProgressTicker()
            outputGateway.updateNotification(false)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, pos)
            outputGateway.emitPlaybackEvent("paused", pos)
        }
    }

    fun pausePlayback() {
        pausedByTransientFocusLoss = false
        pauseInternal(clearTransientFlag = true)
    }

    fun resumePlayback() {
        if (!hasActivePlayer) {
            return
        }
        pausedByTransientFocusLoss = false

        if (isPrepared && isPlayingNow && playerGateway.isPlaying()) {
            return
        }

        if (!ensureAudioFocus()) {
            playWhenPrepared = false
            isPlayingNow = false
            outputGateway.cancelProgressTicker()
            val pos = safeCurrentPosition()
            outputGateway.updateNotification(false)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, pos)
            outputGateway.emitPlaybackEvent("paused", pos)
            return
        }

        playWhenPrepared = true
        if (!isPrepared) {
            val pos = safeCurrentPosition()
            outputGateway.updateNotification(true)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PLAYING, pos)
            return
        }

        applyEffectiveVolume()
        if (!playerGateway.isPlaying()) {
            if (!playerGateway.start()) {
                isPlayingNow = false
                playWhenPrepared = false
                val pos = safeCurrentPosition()
                outputGateway.updateNotification(false)
                outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, pos)
                outputGateway.emitPlaybackEvent("paused", pos)
                return
            }
        }
        isPlayingNow = true
        val pos = safeCurrentPosition()
        outputGateway.updateSessionAndNotifyPlaying(pos)
    }

    fun seekTo(positionMs: Long) {
        if (!hasActivePlayer) {
            return
        }
        val clamped = positionMs.coerceAtLeast(0L)
        if (!isPrepared) {
            pendingSeekMs = clamped
            outputGateway.updateMediaSessionState(
                if (playWhenPrepared) PlaybackSessionState.PLAYING else PlaybackSessionState.PAUSED,
                clamped,
            )
            outputGateway.emitPlaybackEvent("position", clamped)
            return
        }
        playerGateway.seekTo(clamped)
        val pos = safeCurrentPosition()
        outputGateway.updateMediaSessionState(
            if (isPlayingNow) PlaybackSessionState.PLAYING else PlaybackSessionState.PAUSED,
            pos,
        )
        outputGateway.emitPlaybackEvent("position", pos)
    }

    fun setVolume(volume: Float) {
        currentVolume = volume.coerceIn(0f, 1f)
        if (hasActivePlayer && isPrepared) {
            applyEffectiveVolume()
        }
    }

    fun stopPlayback(stopGen: Long) {
        if (stopGen < activeGen) {
            return
        }
        stopAndAbandonInternal(newGen = stopGen, emitStopped = true)
        outputGateway.stopServiceIfIdle(stopGen)
    }

    fun onDestroy(destroyGen: Long) {
        stopAndAbandonInternal(newGen = maxOf(destroyGen, activeGen), emitStopped = false)
    }

    fun onCompletion(gen: Long) {
        if (gen != activeGen || !hasActivePlayer) {
            return
        }
        clearPendingSwitchInternal(cancelGateway = true)
        isPlayingNow = false
        playWhenPrepared = false
        pausedByTransientFocusLoss = false
        outputGateway.cancelProgressTicker()
        outputGateway.updateNotification(false)
        outputGateway.updateMediaSessionState(PlaybackSessionState.STOPPED, currentDurationMs)
        outputGateway.emitPlaybackEvent("completed", currentDurationMs)
    }

    fun onError(gen: Long, what: Int) {
        if (gen != activeGen) {
            return
        }
        clearPendingSwitchInternal(cancelGateway = true)
        outputGateway.cancelProgressTicker()
        releasePlayerOnly()
        isPlayingNow = false
        playWhenPrepared = false
        isPrepared = false
        pausedByTransientFocusLoss = false
        isDucked = false
        pendingSeekMs = null
        abandonActiveFocus()
        outputGateway.updateNotification(false)
        outputGateway.updateMediaSessionState(PlaybackSessionState.STOPPED, 0L)
        outputGateway.emitPlaybackEvent("error", what.toLong())
    }

    fun onAudioFocusChange(focusToken: Long, change: AudioFocusChangeEvent) {
        // Ignore stale focus callbacks from superseded or abandoned requests/sessions.
        val activeToken = activeFocusToken ?: return
        if (activeToken != focusToken || !hasActivePlayer) {
            return
        }

        when (change) {
            AudioFocusChangeEvent.LOSS -> {
                hasAudioFocus = false
                pausedByTransientFocusLoss = false
                isDucked = false
                abandonExactFocusToken(focusToken)
                pauseInternal(clearTransientFlag = true)
            }
            AudioFocusChangeEvent.LOSS_TRANSIENT -> {
                val wasActive = isPlayingNow || (!isPrepared && playWhenPrepared)
                hasAudioFocus = false
                isDucked = false
                if (wasActive) {
                    pausedByTransientFocusLoss = true
                    pauseInternal(clearTransientFlag = false)
                }
            }
            AudioFocusChangeEvent.LOSS_TRANSIENT_CAN_DUCK -> {
                isDucked = true
                if (isPrepared) {
                    applyEffectiveVolume()
                }
            }
            AudioFocusChangeEvent.GAIN -> {
                hasAudioFocus = true
                isDucked = false
                if (isPrepared) {
                    applyEffectiveVolume()
                }
                if (pausedByTransientFocusLoss) {
                    pausedByTransientFocusLoss = false
                    resumeAfterTransientFocusGain()
                }
            }
        }
    }

    fun pollProgressTick(): Long? {
        if (!hasActivePlayer || !isPrepared || !isPlayingNow) {
            return null
        }
        val pos = safeCurrentPosition()
        outputGateway.emitPlaybackEvent("position", pos)
        outputGateway.updateMediaSessionState(PlaybackSessionState.PLAYING, pos)
        return pos
    }

    private fun resumeAfterTransientFocusGain() {
        if (!hasActivePlayer || !hasAudioFocus) {
            return
        }
        playWhenPrepared = true
        if (!isPrepared) {
            val pos = safeCurrentPosition()
            outputGateway.updateNotification(true)
            outputGateway.updateMediaSessionState(PlaybackSessionState.PLAYING, pos)
            return
        }
        applyEffectiveVolume()
        if (!playerGateway.isPlaying()) {
            if (!playerGateway.start()) {
                isPlayingNow = false
                playWhenPrepared = false
                val pos = safeCurrentPosition()
                outputGateway.updateNotification(false)
                outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, pos)
                outputGateway.emitPlaybackEvent("paused", pos)
                return
            }
        }
        isPlayingNow = true
        val pos = safeCurrentPosition()
        outputGateway.updateSessionAndNotifyPlaying(pos)
    }

    private fun pauseInternal(clearTransientFlag: Boolean) {
        if (!hasActivePlayer) {
            isPlayingNow = false
            playWhenPrepared = false
            if (clearTransientFlag) {
                pausedByTransientFocusLoss = false
            }
            return
        }
        if (clearTransientFlag) {
            pausedByTransientFocusLoss = false
        }
        playWhenPrepared = false
        isPlayingNow = false
        outputGateway.cancelProgressTicker()
        if (isPrepared && playerGateway.isPlaying()) {
            playerGateway.pause()
        }
        val pos = safeCurrentPosition()
        outputGateway.updateMediaSessionState(PlaybackSessionState.PAUSED, pos)
        outputGateway.updateNotification(false)
        outputGateway.emitPlaybackEvent("paused", pos)
    }

    private fun stopAndAbandonInternal(newGen: Long, emitStopped: Boolean) {
        activeGen = newGen
        outputGateway.cancelProgressTicker()
        clearPendingSwitchInternal(cancelGateway = true)
        releasePlayerOnly()
        isPlayingNow = false
        playWhenPrepared = false
        isPrepared = false
        pausedByTransientFocusLoss = false
        isDucked = false
        pendingSeekMs = null
        abandonActiveFocus()
        if (emitStopped) {
            outputGateway.updateMediaSessionState(PlaybackSessionState.STOPPED, 0L)
        }
    }

    private fun ensureAudioFocus(): Boolean {
        if (hasAudioFocus && activeFocusToken != null) {
            return true
        }
        // Abandon any suspended/transient request before creating a new epoch so Android never holds two.
        abandonActiveFocus()
        val token = nextFocusToken++
        activeFocusToken = token
        val granted = focusGateway.requestAudioFocus(token)
        if (!granted) {
            if (activeFocusToken == token) {
                activeFocusToken = null
            }
            hasAudioFocus = false
            return false
        }
        hasAudioFocus = true
        return true
    }

    private fun abandonActiveFocus() {
        val token = activeFocusToken ?: run {
            hasAudioFocus = false
            return
        }
        activeFocusToken = null
        hasAudioFocus = false
        focusGateway.abandonAudioFocus(token)
    }

    private fun abandonExactFocusToken(expectedToken: Long) {
        if (activeFocusToken == expectedToken) {
            activeFocusToken = null
            hasAudioFocus = false
        }
        focusGateway.abandonAudioFocus(expectedToken)
    }

    private fun releasePlayerOnly() {
        if (hasActivePlayer) {
            hasActivePlayer = false
            isPrepared = false
            playerGateway.release()
        }
    }

    private fun clearPendingSwitchInternal(cancelGateway: Boolean) {
        pendingSwitchAttemptId = null
        pendingSwitchFallbackPosMs = 0L
        if (cancelGateway) {
            playerGateway.cancelPendingSwitch()
        }
    }

    private fun effectiveVolume(): Float = if (isDucked) currentVolume * 0.35f else currentVolume

    private fun applyEffectiveVolume() {
        playerGateway.setVolume(effectiveVolume())
    }

    private fun safeCurrentPosition(): Long {
        if (!hasActivePlayer || !isPrepared) {
            return (pendingSeekMs ?: 0L).coerceAtLeast(0L)
        }
        return playerGateway.currentPositionMs().coerceAtLeast(0L)
    }

    private fun PlaybackOutputGateway.updateSessionAndNotifyPlaying(pos: Long) {
        updateMediaSessionState(PlaybackSessionState.PLAYING, pos)
        updateNotification(true)
        emitPlaybackEvent("playing", pos)
        cancelProgressTicker()
        scheduleProgressTicker()
    }
}
