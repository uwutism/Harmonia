package dev.harmonia.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.MediaMetadataRetriever
import android.media.MediaPlayer
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.util.Log
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Foreground Android media playback service streaming directly from Harmonia's HTTP Range
 * `/api/v1/stream/{track_id}` endpoint with `Authorization: Bearer` headers (never query tokens).
 */
class HarmoniaAudioService : Service() {
    companion object {
        const val ACTION_PLAY = "dev.harmonia.android.action.PLAY"
        const val ACTION_PAUSE = "dev.harmonia.android.action.PAUSE"
        const val ACTION_RESUME = "dev.harmonia.android.action.RESUME"
        const val ACTION_STOP = "dev.harmonia.android.action.STOP"
        const val ACTION_NEXT = "dev.harmonia.android.action.NEXT"
        const val ACTION_PREV = "dev.harmonia.android.action.PREV"
        const val ACTION_SEEK = "dev.harmonia.android.action.SEEK"
        const val ACTION_VOLUME = "dev.harmonia.android.action.VOLUME"
        const val ACTION_SWITCH_QUALITY = "dev.harmonia.android.action.SWITCH_QUALITY"

        const val EXTRA_STREAM_URL = "stream_url"
        const val EXTRA_TOKEN = "token"
        const val EXTRA_TRACK_ID = "track_id"
        const val EXTRA_TITLE = "title"
        const val EXTRA_ARTIST = "artist"
        const val EXTRA_ALBUM = "album"
        const val EXTRA_ARTWORK_URL = "artwork_url"
        const val EXTRA_DURATION_MS = "duration_ms"
        const val EXTRA_POSITION_MS = "position_ms"
        const val EXTRA_VOLUME = "volume"

        private const val TAG = "HarmoniaAudioService"
        private const val CHANNEL_ID = "harmonia_media_playback"
        private const val NOTIF_ID = 4108
        private const val CANDIDATE_SEEK_GUARD_MS = 1500L
    }

    private class PendingCandidate(
        val attemptId: Long,
        val baseGen: Long,
        val trackId: String,
        val openToken: Long,
        val cancelled: AtomicBoolean = AtomicBoolean(false),
        @Volatile var player: MediaPlayer? = null,
        @Volatile var dataSource: HarmoniaMediaDataSource? = null,
        @Volatile var sessionId: Long = -1L,
        @Volatile var prepared: Boolean = false,
        @Volatile var seekTargetMs: Long = 0L,
    )

    private var player: MediaPlayer? = null
    @Volatile
    private var activeDataSource: HarmoniaMediaDataSource? = null
    @Volatile
    private var activeSessionId: Long = -1L
    @Volatile
    private var activeTrackId: String = ""
    @Volatile
    private var activeOpenToken: Long = 0L
    @Volatile
    private var pendingCandidate: PendingCandidate? = null
    private lateinit var mediaSession: MediaSession
    private lateinit var audioManager: AudioManager
    private val focusRequests = HashMap<Long, AudioFocusRequest>()
    private lateinit var workerThread: HandlerThread
    private lateinit var workerHandler: Handler
    private lateinit var artworkExecutor: ExecutorService
    private lateinit var streamOpenExecutor: ExecutorService
    private val streamGeneration = AtomicLong(0L)
    private val switchAttemptSeq = AtomicLong(0L)
    private val openTokenSeq = AtomicLong(0L)
    private lateinit var controller: HarmoniaPlaybackController

    @Volatile
    private var currentTitle: String = "Harmonia"
    @Volatile
    private var currentArtist: String = ""
    @Volatile
    private var currentAlbum: String = ""
    @Volatile
    private var currentDurationMs: Long = 0L
    @Volatile
    private var currentArtwork: Bitmap? = null

    private val progressTicker = object : Runnable {
        override fun run() {
            if (controller.pollProgressTick() != null) {
                workerHandler.postDelayed(this, 500L)
            }
        }
    }

    private fun mapFocusChange(change: Int): AudioFocusChangeEvent? = when (change) {
        AudioManager.AUDIOFOCUS_LOSS -> AudioFocusChangeEvent.LOSS
        AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> AudioFocusChangeEvent.LOSS_TRANSIENT
        AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> AudioFocusChangeEvent.LOSS_TRANSIENT_CAN_DUCK
        AudioManager.AUDIOFOCUS_GAIN -> AudioFocusChangeEvent.GAIN
        else -> null
    }

    private object JniStreamDataSourceGateway : StreamDataSourceGateway {
        override fun readAt(
            sessionId: Long,
            gen: Long,
            position: Long,
            buffer: ByteArray,
            offset: Int,
            size: Int,
        ): Int = HarmoniaBridge.nativeStreamReadAt(sessionId, gen, position, buffer, offset, size)

        override fun getSize(sessionId: Long): Long = HarmoniaBridge.nativeStreamSize(sessionId)

        override fun close(sessionId: Long) {
            HarmoniaBridge.nativeStreamClose(sessionId)
        }
    }

    private fun closeActiveDataSource() {
        val ds = activeDataSource
        activeDataSource = null
        activeSessionId = -1L
        try {
            ds?.cancel()
        } catch (_: Exception) {
        }
        try {
            ds?.close()
        } catch (_: Exception) {
        }
    }

    private fun cancelOpenToken(token: Long) {
        if (token > 0L && !HarmoniaBridge.isLiteBuild()) {
            try {
                HarmoniaBridge.nativeStreamCancelOpen(token)
            } catch (_: Throwable) {
            }
        }
    }

    private fun cancelActiveOpenIfAny() {
        val tok = activeOpenToken
        activeOpenToken = 0L
        cancelOpenToken(tok)
    }

    private fun cancelPendingCandidateInternal() {
        val cand = pendingCandidate ?: return
        pendingCandidate = null
        cand.cancelled.set(true)
        cancelOpenToken(cand.openToken)
        val ds = cand.dataSource
        cand.dataSource = null
        val mp = cand.player
        cand.player = null
        val sid = cand.sessionId
        cand.sessionId = -1L
        try {
            ds?.cancel()
        } catch (_: Exception) {
        }
        try {
            mp?.setOnSeekCompleteListener(null)
        } catch (_: Exception) {
        }
        try {
            mp?.stop()
        } catch (_: Exception) {
        }
        try {
            mp?.release()
        } catch (_: Exception) {
        }
        try {
            ds?.close()
        } catch (_: Exception) {
        }
        if (ds == null && sid > 0L && !HarmoniaBridge.isLiteBuild()) {
            try {
                HarmoniaBridge.nativeStreamClose(sid)
            } catch (_: Throwable) {
            }
        }
    }

    private fun commitStreamInfoForSession(trackId: String, sessionId: Long) {
        if (sessionId <= 0L || HarmoniaBridge.isLiteBuild()) return
        try {
            val raw = HarmoniaBridge.nativeStreamInfo(sessionId)
            if (raw.isNotEmpty()) {
                val parts = raw.split('\n', limit = 2)
                val quality = parts.getOrElse(0) { "" }.trim()
                val format = parts.getOrElse(1) { "" }.trim()
                if (quality.isNotEmpty() || format.isNotEmpty()) {
                    HarmoniaBridge.nativeOnStreamInfo(trackId, quality, format)
                }
            }
        } catch (_: Throwable) {
        }
    }

    private fun seekPlayerClosest(mp: MediaPlayer, positionMs: Long) {
        val clamped = positionMs.coerceAtLeast(0L)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            mp.seekTo(clamped, MediaPlayer.SEEK_CLOSEST)
        } else {
            mp.seekTo(clamped.toInt())
        }
    }

    private fun safePlayerPosition(mp: MediaPlayer?): Long = try {
        mp?.currentPosition?.toLong()?.coerceAtLeast(0L) ?: 0L
    } catch (_: IllegalStateException) {
        0L
    }

    private fun createController(): HarmoniaPlaybackController {
        val focusGateway = object : AudioFocusGateway {
            override fun requestAudioFocus(focusToken: Long): Boolean {
                val attrs = AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build()
                val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                    .setAudioAttributes(attrs)
                    .setOnAudioFocusChangeListener({ change ->
                        val mapped = mapFocusChange(change) ?: return@setOnAudioFocusChangeListener
                        controller.onAudioFocusChange(focusToken, mapped)
                    }, workerHandler)
                    .build()
                val granted =
                    audioManager.requestAudioFocus(req) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
                if (granted) {
                    focusRequests[focusToken] = req
                }
                return granted
            }

            override fun abandonAudioFocus(focusToken: Long) {
                val exactReq = focusRequests.remove(focusToken) ?: return
                audioManager.abandonAudioFocusRequest(exactReq)
            }
        }

        val playerGateway = object : MediaPlayerGateway {
            override fun prepareStream(
                gen: Long,
                streamUrl: String,
                authToken: String,
                trackId: String,
            ): Boolean {
                cancelActiveOpenIfAny()
                closeActiveDataSource()
                activeTrackId = trackId

                val parsedUri = Uri.parse(streamUrl)
                val isContent = parsedUri.scheme.equals("content", ignoreCase = true)
                val isFile = parsedUri.scheme.equals("file", ignoreCase = true)
                val isRemoteHttp = parsedUri.scheme.equals("http", ignoreCase = true) ||
                    parsedUri.scheme.equals("https", ignoreCase = true)

                if (isRemoteHttp && !HarmoniaBridge.isLiteBuild() && trackId.isNotBlank()) {
                    val openToken = openTokenSeq.incrementAndGet()
                    activeOpenToken = openToken
                    streamOpenExecutor.execute {
                        if (streamGeneration.get() != gen) return@execute
                        val sessionId = try {
                            HarmoniaBridge.nativeStreamOpenCancellable(
                                trackId,
                                streamUrl,
                                authToken,
                                gen,
                                openToken,
                            )
                        } catch (t: Throwable) {
                            Log.w(TAG, "nativeStreamOpenCancellable threw gen=$gen: ${t.message}")
                            -1L
                        }
                        if (sessionId <= 0L) {
                            val detail = try {
                                HarmoniaBridge.nativeStreamLastError()
                            } catch (_: Throwable) {
                                ""
                            }
                            Log.w(TAG, "Stream open failed gen=$gen code=$sessionId detail=$detail")
                            if (sessionId != -3L) {
                                workerHandler.post {
                                    if (streamGeneration.get() == gen) {
                                        controller.onError(gen, sessionId.toInt())
                                    }
                                }
                            }
                            return@execute
                        }
                        if (streamGeneration.get() != gen) {
                            try {
                                HarmoniaBridge.nativeStreamClose(sessionId)
                            } catch (_: Throwable) {
                            }
                            return@execute
                        }
                        workerHandler.post {
                            if (streamGeneration.get() != gen) {
                                try {
                                    HarmoniaBridge.nativeStreamClose(sessionId)
                                } catch (_: Throwable) {
                                }
                                return@post
                            }
                            val ds = HarmoniaMediaDataSource(
                                sessionId = sessionId,
                                expectedGen = gen,
                                currentGenProvider = { streamGeneration.get() },
                                gateway = JniStreamDataSourceGateway,
                            )
                            val mp = buildActiveMediaPlayer(gen, trackId, sessionId)
                            player = mp
                            activeDataSource = ds
                            activeSessionId = sessionId
                            try {
                                mp.setDataSource(ds)
                                mp.prepareAsync()
                            } catch (e: Exception) {
                                Log.w(TAG, "MediaPlayer prepare failed gen=$gen: ${e.message}")
                                closeActiveDataSource()
                                try {
                                    mp.release()
                                } catch (_: Exception) {
                                }
                                if (player === mp) {
                                    player = null
                                }
                                controller.onError(gen, -1)
                            }
                        }
                    }
                    return true
                }

                val mp = buildActiveMediaPlayer(gen, trackId, -1L)
                player = mp
                return try {
                    if (isContent) {
                        mp.setDataSource(applicationContext, parsedUri)
                    } else if (isFile) {
                        val filePath = parsedUri.path
                        if (filePath.isNullOrEmpty()) {
                            throw IllegalArgumentException("Empty file:// path")
                        }
                        mp.setDataSource(filePath)
                    } else {
                        val headers = HashMap<String, String>()
                        if (authToken.isNotEmpty()) {
                            headers["Authorization"] = "Bearer $authToken"
                        }
                        mp.setDataSource(applicationContext, parsedUri, headers)
                    }
                    mp.prepareAsync()
                    true
                } catch (e: Exception) {
                    Log.w(TAG, "Direct MediaPlayer prepare failed gen=$gen: ${e.message}")
                    closeActiveDataSource()
                    try {
                        mp.release()
                    } catch (_: Exception) {
                    }
                    if (player === mp) {
                        player = null
                    }
                    false
                }
            }

            private fun buildActiveMediaPlayer(
                gen: Long,
                trackId: String,
                sessionId: Long,
            ): MediaPlayer = MediaPlayer().apply {
                setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .build()
                )
                setOnPreparedListener { readyPlayer ->
                    workerHandler.post {
                        if (player !== readyPlayer || streamGeneration.get() != gen) {
                            try {
                                readyPlayer.release()
                            } catch (_: Exception) {
                            }
                            return@post
                        }
                        if (sessionId > 0L) {
                            commitStreamInfoForSession(trackId, sessionId)
                        }
                        controller.onPrepared(gen)
                    }
                }
                setOnCompletionListener { completedPlayer ->
                    workerHandler.post {
                        if (player !== completedPlayer || streamGeneration.get() != gen) {
                            return@post
                        }
                        controller.onCompletion(gen)
                    }
                }
                setOnErrorListener { errorPlayer, what, extra ->
                    workerHandler.post {
                        if (player !== errorPlayer || streamGeneration.get() != gen) {
                            return@post
                        }
                        Log.w(TAG, "Active MediaPlayer error gen=$gen what=$what extra=$extra")
                        controller.onError(gen, what)
                    }
                    true
                }
            }

            override fun prepareStreamSwitch(
                attemptId: Long,
                baseGen: Long,
                streamUrl: String,
                authToken: String,
                trackId: String,
            ): Boolean {
                cancelPendingCandidateInternal()
                if (streamGeneration.get() != baseGen || switchAttemptSeq.get() != attemptId) {
                    return false
                }
                val parsedUri = Uri.parse(streamUrl)
                val isRemoteHttp = parsedUri.scheme.equals("http", ignoreCase = true) ||
                    parsedUri.scheme.equals("https", ignoreCase = true)
                if (!isRemoteHttp) {
                    return false
                }

                val openToken = openTokenSeq.incrementAndGet()
                val candidate = PendingCandidate(
                    attemptId = attemptId,
                    baseGen = baseGen,
                    trackId = trackId,
                    openToken = openToken,
                )
                pendingCandidate = candidate
                val useRustCache = !HarmoniaBridge.isLiteBuild() && trackId.isNotBlank()

                streamOpenExecutor.execute {
                    if (candidate.cancelled.get() ||
                        streamGeneration.get() != baseGen ||
                        switchAttemptSeq.get() != attemptId
                    ) {
                        return@execute
                    }

                    var openedSessionId = -1L
                    if (useRustCache) {
                        openedSessionId = try {
                            HarmoniaBridge.nativeStreamOpenCancellable(
                                trackId,
                                streamUrl,
                                authToken,
                                baseGen,
                                openToken,
                            )
                        } catch (t: Throwable) {
                            Log.w(TAG, "Quality switch nativeStreamOpen threw attempt=$attemptId: ${t.message}")
                            -1L
                        }
                        if (openedSessionId <= 0L) {
                            val detail = try {
                                HarmoniaBridge.nativeStreamLastError()
                            } catch (_: Throwable) {
                                ""
                            }
                            Log.w(
                                TAG,
                                "Quality switch open failed attempt=$attemptId code=$openedSessionId detail=$detail",
                            )
                            workerHandler.post {
                                if (pendingCandidate === candidate) {
                                    pendingCandidate = null
                                }
                                controller.onSwitchError(attemptId, openedSessionId)
                            }
                            return@execute
                        }
                        if (candidate.cancelled.get() ||
                            streamGeneration.get() != baseGen ||
                            switchAttemptSeq.get() != attemptId
                        ) {
                            try {
                                HarmoniaBridge.nativeStreamClose(openedSessionId)
                            } catch (_: Throwable) {
                            }
                            return@execute
                        }
                    }

                    workerHandler.post {
                        if (candidate.cancelled.get() ||
                            pendingCandidate !== candidate ||
                            streamGeneration.get() != baseGen ||
                            switchAttemptSeq.get() != attemptId
                        ) {
                            if (openedSessionId > 0L) {
                                try {
                                    HarmoniaBridge.nativeStreamClose(openedSessionId)
                                } catch (_: Throwable) {
                                }
                            }
                            return@post
                        }

                        candidate.sessionId = openedSessionId
                        val mp = MediaPlayer().apply {
                            setAudioAttributes(
                                AudioAttributes.Builder()
                                    .setUsage(AudioAttributes.USAGE_MEDIA)
                                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                                    .build()
                            )
                            setOnPreparedListener { readyPlayer ->
                                workerHandler.post {
                                    if (candidate.cancelled.get() ||
                                        pendingCandidate !== candidate ||
                                        streamGeneration.get() != baseGen ||
                                        switchAttemptSeq.get() != attemptId
                                    ) {
                                        try {
                                            readyPlayer.release()
                                        } catch (_: Exception) {
                                        }
                                        try {
                                            candidate.dataSource?.close()
                                        } catch (_: Exception) {
                                        }
                                        return@post
                                    }

                                    // Capture LIVE active player position right before swap, then pre-seek
                                    // the candidate while the active player keeps playing seamlessly.
                                    val livePos = safePlayerPosition(player)
                                    candidate.seekTargetMs = livePos
                                    if (livePos > 0L) {
                                        val completed = AtomicBoolean(false)
                                        val finishSeek = Runnable {
                                            if (!completed.compareAndSet(false, true)) return@Runnable
                                            try {
                                                readyPlayer.setOnSeekCompleteListener(null)
                                            } catch (_: Exception) {
                                            }
                                            if (candidate.cancelled.get() ||
                                                pendingCandidate !== candidate ||
                                                streamGeneration.get() != baseGen ||
                                                switchAttemptSeq.get() != attemptId
                                            ) {
                                                return@Runnable
                                            }
                                            candidate.prepared = true
                                            controller.onSwitchPrepared(attemptId)
                                        }
                                        readyPlayer.setOnSeekCompleteListener {
                                            workerHandler.post(finishSeek)
                                        }
                                        workerHandler.postDelayed(finishSeek, CANDIDATE_SEEK_GUARD_MS)
                                        try {
                                            seekPlayerClosest(readyPlayer, livePos)
                                        } catch (e: Exception) {
                                            Log.w(TAG, "Candidate pre-swap seek failed attempt=$attemptId: ${e.message}")
                                            finishSeek.run()
                                        }
                                    } else {
                                        candidate.prepared = true
                                        controller.onSwitchPrepared(attemptId)
                                    }
                                }
                            }
                            setOnCompletionListener { completedPlayer ->
                                workerHandler.post {
                                    if (player !== completedPlayer || streamGeneration.get() != baseGen) {
                                        return@post
                                    }
                                    controller.onCompletion(baseGen)
                                }
                            }
                            setOnErrorListener { errorPlayer, what, extra ->
                                workerHandler.post {
                                    if (errorPlayer === player) {
                                        if (streamGeneration.get() == baseGen) {
                                            Log.w(TAG, "Swapped MediaPlayer error gen=$baseGen what=$what extra=$extra")
                                            controller.onError(baseGen, what)
                                        }
                                        return@post
                                    }
                                    Log.w(TAG, "Candidate MediaPlayer error attempt=$attemptId what=$what extra=$extra")
                                    try {
                                        errorPlayer.setOnSeekCompleteListener(null)
                                    } catch (_: Exception) {
                                    }
                                    try {
                                        errorPlayer.release()
                                    } catch (_: Exception) {
                                    }
                                    try {
                                        candidate.dataSource?.cancel()
                                    } catch (_: Exception) {
                                    }
                                    try {
                                        candidate.dataSource?.close()
                                    } catch (_: Exception) {
                                    }
                                    if (pendingCandidate === candidate) {
                                        pendingCandidate = null
                                    }
                                    if (!candidate.cancelled.get()) {
                                        val code = if (extra != 0) extra.toLong() else what.toLong()
                                        controller.onSwitchError(attemptId, code)
                                    }
                                }
                                true
                            }
                        }

                        candidate.player = mp
                        try {
                            if (useRustCache) {
                                val ds = HarmoniaMediaDataSource(
                                    sessionId = openedSessionId,
                                    expectedGen = baseGen,
                                    currentGenProvider = { streamGeneration.get() },
                                    gateway = JniStreamDataSourceGateway,
                                    cancelledProvider = { candidate.cancelled.get() },
                                )
                                candidate.dataSource = ds
                                mp.setDataSource(ds)
                            } else {
                                val headers = HashMap<String, String>()
                                if (authToken.isNotEmpty()) {
                                    headers["Authorization"] = "Bearer $authToken"
                                }
                                mp.setDataSource(applicationContext, parsedUri, headers)
                            }
                            mp.prepareAsync()
                        } catch (e: Exception) {
                            Log.w(TAG, "Candidate prepareAsync failed attempt=$attemptId: ${e.message}")
                            cancelPendingCandidateInternal()
                            controller.onSwitchError(attemptId, -1L)
                        }
                    }
                }
                return true
            }

            override fun commitStreamSwitch(
                attemptId: Long,
                resumePositionMs: Long,
                effectiveVolume: Float,
                shouldPlay: Boolean,
            ): Boolean {
                val candidate = pendingCandidate ?: return false
                if (candidate.attemptId != attemptId ||
                    !candidate.prepared ||
                    candidate.cancelled.get() ||
                    streamGeneration.get() != candidate.baseGen
                ) {
                    return false
                }
                val readyPlayer = candidate.player ?: return false
                pendingCandidate = null

                val oldPlayer = player
                val oldDataSource = activeDataSource

                try {
                    readyPlayer.setVolume(effectiveVolume, effectiveVolume)
                } catch (_: IllegalStateException) {
                }
                if (candidate.seekTargetMs == 0L && resumePositionMs > 0L) {
                    try {
                        seekPlayerClosest(readyPlayer, resumePositionMs)
                    } catch (_: IllegalStateException) {
                    }
                }

                player = readyPlayer
                activeDataSource = candidate.dataSource
                activeSessionId = candidate.sessionId
                activeTrackId = candidate.trackId

                if (shouldPlay) {
                    try {
                        readyPlayer.start()
                    } catch (e: IllegalStateException) {
                        Log.w(TAG, "Swapped candidate start failed attempt=$attemptId: ${e.message}")
                    }
                }

                try {
                    oldDataSource?.cancel()
                } catch (_: Exception) {
                }
                try {
                    oldPlayer?.stop()
                } catch (_: Exception) {
                }
                try {
                    oldPlayer?.release()
                } catch (_: Exception) {
                }
                try {
                    oldDataSource?.close()
                } catch (_: Exception) {
                }

                commitStreamInfoForSession(candidate.trackId, candidate.sessionId)
                return true
            }

            override fun cancelPendingSwitch() {
                cancelPendingCandidateInternal()
            }

            override fun isPlaying(): Boolean = try {
                player?.isPlaying == true
            } catch (_: IllegalStateException) {
                false
            }

            override fun currentPositionMs(): Long = safePlayerPosition(player)

            override fun start(): Boolean {
                val mp = player ?: return false
                return try {
                    mp.start()
                    true
                } catch (_: IllegalStateException) {
                    false
                }
            }

            override fun pause(): Boolean {
                val mp = player ?: return false
                return try {
                    if (mp.isPlaying) {
                        mp.pause()
                    }
                    true
                } catch (_: IllegalStateException) {
                    false
                }
            }

            override fun seekTo(positionMs: Long): Boolean {
                val mp = player ?: return false
                return try {
                    seekPlayerClosest(mp, positionMs)
                    true
                } catch (_: IllegalStateException) {
                    false
                }
            }

            override fun setVolume(volume: Float) {
                try {
                    player?.setVolume(volume, volume)
                } catch (_: IllegalStateException) {
                }
            }

            override fun release() {
                cancelActiveOpenIfAny()
                cancelPendingCandidateInternal()
                player?.let { mp ->
                    try {
                        mp.stop()
                    } catch (_: Exception) {
                    }
                    try {
                        mp.release()
                    } catch (_: Exception) {
                    }
                }
                player = null
                closeActiveDataSource()
            }
        }

        val outputGateway = object : PlaybackOutputGateway {
            override fun updateNotification(playing: Boolean) {
                this@HarmoniaAudioService.updateNotification(playing)
            }

            override fun updateMediaSessionState(state: PlaybackSessionState, positionMs: Long) {
                val sessionState = when (state) {
                    PlaybackSessionState.PLAYING -> PlaybackState.STATE_PLAYING
                    PlaybackSessionState.PAUSED -> PlaybackState.STATE_PAUSED
                    PlaybackSessionState.STOPPED -> PlaybackState.STATE_STOPPED
                }
                this@HarmoniaAudioService.updateSessionPlaybackState(sessionState, positionMs)
            }

            override fun emitPlaybackEvent(event: String, positionMs: Long) {
                HarmoniaBridge.nativeOnPlaybackEvent(event, positionMs)
            }

            override fun scheduleProgressTicker() {
                workerHandler.post(progressTicker)
            }

            override fun cancelProgressTicker() {
                workerHandler.removeCallbacks(progressTicker)
            }

            override fun stopServiceIfIdle(stopGen: Long) {
                if (streamGeneration.get() == stopGen) {
                    stopForeground(STOP_FOREGROUND_REMOVE)
                    stopSelf()
                }
            }
        }

        return HarmoniaPlaybackController(focusGateway, playerGateway, outputGateway)
    }

    override fun onCreate() {
        super.onCreate()
        HarmoniaBridge.ensureLoaded()
        HarmoniaBridge.initAppContext(applicationContext)
        ensureChannel()
        workerThread = HandlerThread("HarmoniaAudioWorker").apply { start() }
        workerHandler = Handler(workerThread.looper)
        artworkExecutor = Executors.newSingleThreadExecutor()
        streamOpenExecutor = Executors.newFixedThreadPool(2)
        audioManager = getSystemService(Context.AUDIO_SERVICE) as AudioManager
        controller = createController()
        mediaSession = MediaSession(this, "HarmoniaMediaSession").apply {
            val playbackCtrl = this@HarmoniaAudioService.controller
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() {
                    workerHandler.post { playbackCtrl.resumePlayback() }
                }
                override fun onPause() {
                    workerHandler.post { playbackCtrl.pausePlayback() }
                }
                override fun onSkipToNext() {
                    HarmoniaBridge.nativeOnPlaybackEvent("next", 0L)
                }
                override fun onSkipToPrevious() {
                    HarmoniaBridge.nativeOnPlaybackEvent("prev", 0L)
                }
                override fun onSeekTo(pos: Long) {
                    workerHandler.post { playbackCtrl.seekTo(pos) }
                }
                override fun onStop() {
                    val stopGen = streamGeneration.incrementAndGet()
                    switchAttemptSeq.incrementAndGet()
                    cancelActiveOpenIfAny()
                    pendingCandidate?.let {
                        it.cancelled.set(true)
                        cancelOpenToken(it.openToken)
                    }
                    workerHandler.post { playbackCtrl.stopPlayback(stopGen) }
                }
            })
            isActive = true
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_PLAY -> {
                val streamUrl = intent.getStringExtra(EXTRA_STREAM_URL) ?: return START_NOT_STICKY
                val token = intent.getStringExtra(EXTRA_TOKEN) ?: ""
                val trackId = intent.getStringExtra(EXTRA_TRACK_ID) ?: ""
                val artworkUrl = intent.getStringExtra(EXTRA_ARTWORK_URL) ?: ""
                currentTitle = intent.getStringExtra(EXTRA_TITLE) ?: "Harmonia"
                currentArtist = intent.getStringExtra(EXTRA_ARTIST) ?: ""
                currentAlbum = intent.getStringExtra(EXTRA_ALBUM) ?: ""
                val durationMs = intent.getLongExtra(EXTRA_DURATION_MS, 0L)
                currentDurationMs = durationMs
                val volume = intent.getFloatExtra(EXTRA_VOLUME, 1.0f).coerceIn(0f, 1f)
                currentArtwork = null

                val gen = streamGeneration.incrementAndGet()
                switchAttemptSeq.incrementAndGet()
                cancelActiveOpenIfAny()
                pendingCandidate?.let {
                    it.cancelled.set(true)
                    cancelOpenToken(it.openToken)
                }
                startForeground(NOTIF_ID, buildNotification(true))
                updateSessionMetadata(null)

                workerHandler.post {
                    if (streamGeneration.get() != gen) return@post
                    controller.setMetadataDurationAndVolume(durationMs, volume)
                    controller.startStream(gen, streamUrl, token, trackId)
                }
                loadArtworkAsync(gen, artworkUrl, token)
            }
            ACTION_PAUSE -> workerHandler.post { controller.pausePlayback() }
            ACTION_RESUME -> workerHandler.post { controller.resumePlayback() }
            ACTION_NEXT -> HarmoniaBridge.nativeOnPlaybackEvent("next", 0L)
            ACTION_PREV -> HarmoniaBridge.nativeOnPlaybackEvent("prev", 0L)
            ACTION_SEEK -> {
                val pos = intent.getLongExtra(EXTRA_POSITION_MS, 0L)
                workerHandler.post { controller.seekTo(pos) }
            }
            ACTION_VOLUME -> {
                val vol = intent.getFloatExtra(EXTRA_VOLUME, 1.0f).coerceIn(0f, 1f)
                workerHandler.post { controller.setVolume(vol) }
            }
            ACTION_STOP -> {
                val stopGen = streamGeneration.incrementAndGet()
                switchAttemptSeq.incrementAndGet()
                cancelActiveOpenIfAny()
                pendingCandidate?.let {
                    it.cancelled.set(true)
                    cancelOpenToken(it.openToken)
                }
                workerHandler.post { controller.stopPlayback(stopGen) }
            }
            ACTION_SWITCH_QUALITY -> {
                val streamUrl = intent.getStringExtra(EXTRA_STREAM_URL) ?: return START_NOT_STICKY
                val token = intent.getStringExtra(EXTRA_TOKEN) ?: ""
                val trackId = intent.getStringExtra(EXTRA_TRACK_ID) ?: ""
                val fallbackPos = intent.getLongExtra(EXTRA_POSITION_MS, 0L)
                // NEVER increment streamGeneration here: active HarmoniaMediaDataSource must stay
                // alive until the replacement candidate prepares and commits atomically.
                val attemptId = switchAttemptSeq.incrementAndGet()
                pendingCandidate?.let {
                    it.cancelled.set(true)
                    cancelOpenToken(it.openToken)
                }
                workerHandler.post {
                    if (switchAttemptSeq.get() != attemptId) return@post
                    controller.switchStreamQuality(attemptId, streamUrl, token, trackId, fallbackPos)
                }
            }
        }
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Keep foreground playback service alive independently if user swipes the Activity away.
        super.onTaskRemoved(rootIntent)
    }

    private fun updateSessionMetadata(art: Bitmap?) {
        val builder = MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, currentTitle)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, currentArtist)
            .putString(MediaMetadata.METADATA_KEY_ALBUM, currentAlbum)
            .putLong(MediaMetadata.METADATA_KEY_DURATION, currentDurationMs)
        if (art != null) {
            builder.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, art)
        }
        mediaSession.setMetadata(builder.build())
    }

    private fun computeInSampleSize(options: BitmapFactory.Options, maxDim: Int): Int {
        val height = options.outHeight
        val width = options.outWidth
        var inSampleSize = 1
        if (height > maxDim || width > maxDim) {
            val halfHeight = height / 2
            val halfWidth = width / 2
            while ((halfHeight / inSampleSize) >= maxDim && (halfWidth / inSampleSize) >= maxDim) {
                inSampleSize *= 2
            }
        }
        return inSampleSize.coerceAtLeast(1)
    }

    private fun decodeBoundedBitmapFromBytes(bytes: ByteArray, maxDim: Int = 1024): Bitmap? {
        if (bytes.isEmpty()) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        val opts = BitmapFactory.Options().apply {
            inSampleSize = computeInSampleSize(bounds, maxDim)
        }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts)
    }

    private fun decodeBoundedBitmapFromFile(path: String, maxDim: Int = 1024): Bitmap? {
        val file = File(path)
        if (!file.isFile || !file.canRead()) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        val opts = BitmapFactory.Options().apply {
            inSampleSize = computeInSampleSize(bounds, maxDim)
        }
        return BitmapFactory.decodeFile(file.absolutePath, opts)
    }

    private fun loadArtworkAsync(gen: Long, artworkUrl: String, token: String) {
        val trimmed = artworkUrl.trim()
        if (trimmed.isEmpty()) {
            return
        }
        val isHttp = trimmed.startsWith("http://", ignoreCase = true)
        val isContent = trimmed.startsWith("content://", ignoreCase = true)
        val localFilePath = when {
            trimmed.startsWith("file://", ignoreCase = true) -> Uri.parse(trimmed).path
            !isHttp && !isContent -> trimmed
            else -> null
        }
        if (!isHttp && !isContent && localFilePath.isNullOrEmpty()) {
            return
        }

        artworkExecutor.execute {
            if (streamGeneration.get() != gen) return@execute
            var bmp: Bitmap? = null
            var conn: HttpURLConnection? = null
            try {
                when {
                    isHttp -> {
                        conn = (URL(trimmed).openConnection() as HttpURLConnection).apply {
                            requestMethod = "GET"
                            connectTimeout = 5000
                            readTimeout = 8000
                            if (token.isNotEmpty()) {
                                setRequestProperty("Authorization", "Bearer $token")
                            }
                        }
                        if (conn.responseCode in 200..299) {
                            bmp = conn.inputStream.use { stream ->
                                BitmapFactory.decodeStream(stream)
                            }
                        }
                    }
                    isContent -> {
                        val retriever = MediaMetadataRetriever()
                        try {
                            retriever.setDataSource(applicationContext, Uri.parse(trimmed))
                            val embedded = retriever.embeddedPicture
                            if (embedded != null) {
                                bmp = decodeBoundedBitmapFromBytes(embedded)
                            }
                        } finally {
                            try {
                                retriever.release()
                            } catch (_: Exception) {
                            }
                        }
                    }
                    localFilePath != null -> {
                        bmp = decodeBoundedBitmapFromFile(localFilePath)
                    }
                }

                val decoded = bmp
                if (decoded != null && streamGeneration.get() == gen) {
                    workerHandler.post {
                        if (streamGeneration.get() == gen) {
                            currentArtwork = decoded
                            updateSessionMetadata(decoded)
                            if (controller.isPlaying()) {
                                updateNotification(true)
                            }
                        }
                    }
                }
            } catch (_: Throwable) {
                // Artwork failures must never interrupt or fail audio playback.
            } finally {
                conn?.disconnect()
            }
        }
    }

    private fun updateSessionPlaybackState(state: Int, positionMs: Long) {
        val actions = PlaybackState.ACTION_PLAY or
            PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_SKIP_TO_NEXT or
            PlaybackState.ACTION_SKIP_TO_PREVIOUS or
            PlaybackState.ACTION_SEEK_TO or
            PlaybackState.ACTION_STOP
        mediaSession.setPlaybackState(
            PlaybackState.Builder()
                .setActions(actions)
                .setState(state, positionMs, 1.0f)
                .build()
        )
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            if (nm.getNotificationChannel(CHANNEL_ID) == null) {
                nm.createNotificationChannel(
                    NotificationChannel(
                        CHANNEL_ID,
                        "Harmonia Playback",
                        NotificationManager.IMPORTANCE_LOW
                    )
                )
            }
        }
    }

    private fun actionPendingIntent(action: String, code: Int): PendingIntent {
        val intent = Intent(this, HarmoniaAudioService::class.java).apply { this.action = action }
        return PendingIntent.getService(
            this,
            code,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    private fun buildNotification(playing: Boolean): Notification {
        val openApp = Intent(this, HarmoniaActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        val contentPending = PendingIntent.getActivity(
            this,
            0,
            openApp,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val toggleAction = if (playing) ACTION_PAUSE else ACTION_RESUME
        val toggleLabel = if (playing) "Pause" else "Play"
        val toggleIcon = if (playing) {
            android.R.drawable.ic_media_pause
        } else {
            android.R.drawable.ic_media_play
        }

        val prevAction = Notification.Action.Builder(
            Icon.createWithResource(this, android.R.drawable.ic_media_previous),
            "Previous",
            actionPendingIntent(ACTION_PREV, 1)
        ).build()
        val toggleActionObj = Notification.Action.Builder(
            Icon.createWithResource(this, toggleIcon),
            toggleLabel,
            actionPendingIntent(toggleAction, 2)
        ).build()
        val nextAction = Notification.Action.Builder(
            Icon.createWithResource(this, android.R.drawable.ic_media_next),
            "Next",
            actionPendingIntent(ACTION_NEXT, 3)
        ).build()

        val builder = Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(currentTitle)
            .setContentText(currentArtist)
            .setSubText(currentAlbum)
            .setContentIntent(contentPending)
            .setOngoing(playing)
            .addAction(prevAction)
            .addAction(toggleActionObj)
            .addAction(nextAction)
            .setStyle(
                Notification.MediaStyle()
                    .setMediaSession(mediaSession.sessionToken)
                    .setShowActionsInCompactView(0, 1, 2)
            )
        currentArtwork?.let { bmp ->
            builder.setLargeIcon(bmp)
        }
        return builder.build()
    }

    private fun updateNotification(playing: Boolean) {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIF_ID, buildNotification(playing))
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        val destroyGen = streamGeneration.incrementAndGet()
        switchAttemptSeq.incrementAndGet()
        cancelActiveOpenIfAny()
        cancelPendingCandidateInternal()
        workerHandler.removeCallbacks(progressTicker)
        controller.onDestroy(destroyGen)
        for (req in focusRequests.values) {
            audioManager.abandonAudioFocusRequest(req)
        }
        focusRequests.clear()
        streamOpenExecutor.shutdownNow()
        artworkExecutor.shutdownNow()
        workerThread.quitSafely()
        mediaSession.release()
        super.onDestroy()
    }
}
