package dev.harmonia.android

import android.media.MediaDataSource
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Abstraction over Rust's JNI stream-cache session calls so [HarmoniaMediaDataSource]
 * can be unit-tested on the JVM without loading native `.so` libraries.
 */
internal interface StreamDataSourceGateway {
    fun readAt(
        sessionId: Long,
        gen: Long,
        position: Long,
        buffer: ByteArray,
        offset: Int,
        size: Int,
    ): Int

    fun getSize(sessionId: Long): Long
    fun close(sessionId: Long)
}

/**
 * [MediaDataSource] backed by Rust's Stage 5B range-cached streaming session.
 * Enforces generation-ID & per-candidate cancellation, `size == 0` -> `0`,
 * `position >= totalLen` -> `-1` (EOF), distinct `-2` native I/O errors -> [IOException]
 * (so MediaPlayer never mistakes mid-track network drops for clean EOF), and idempotent [close].
 */
internal class HarmoniaMediaDataSource(
    private val sessionId: Long,
    private val expectedGen: Long,
    private val currentGenProvider: () -> Long,
    private val gateway: StreamDataSourceGateway,
    private val cancelledProvider: () -> Boolean = { false },
) : MediaDataSource() {

    companion object {
        const val NATIVE_READ_EOF: Int = -1
        const val NATIVE_READ_IO_ERROR: Int = -2
    }

    private val closed = AtomicBoolean(false)
    private val cancelled = AtomicBoolean(false)
    private val cachedSize = AtomicLong(Long.MIN_VALUE)

    fun isClosed(): Boolean = closed.get()

    fun isCancelled(): Boolean = cancelled.get() || cancelledProvider()

    fun cancel() {
        cancelled.set(true)
    }

    private fun isInvalidated(): Boolean =
        closed.get() || cancelled.get() || cancelledProvider() || currentGenProvider() != expectedGen

    @Throws(IOException::class)
    override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
        if (isInvalidated()) {
            return NATIVE_READ_EOF
        }
        if (position < 0L || offset < 0 || size < 0 || offset > buffer.size || size > buffer.size - offset) {
            return NATIVE_READ_EOF
        }
        if (size == 0) {
            return 0
        }
        val totalSize = getSize()
        if (totalSize >= 0L && position >= totalSize) {
            return NATIVE_READ_EOF
        }
        if (isInvalidated()) {
            return NATIVE_READ_EOF
        }
        val result = gateway.readAt(sessionId, expectedGen, position, buffer, offset, size)
        if (result <= NATIVE_READ_IO_ERROR) {
            if (isInvalidated()) {
                return NATIVE_READ_EOF
            }
            throw IOException("Stream read failed at position=$position (code=$result)")
        }
        return result
    }

    @Throws(IOException::class)
    override fun getSize(): Long {
        if (isInvalidated()) {
            return -1L
        }
        val cached = cachedSize.get()
        if (cached >= 0L) {
            return cached
        }
        val resolved = gateway.getSize(sessionId)
        if (resolved >= 0L) {
            cachedSize.compareAndSet(Long.MIN_VALUE, resolved)
            return resolved
        }
        return -1L
    }

    override fun close() {
        cancelled.set(true)
        if (closed.compareAndSet(false, true)) {
            gateway.close(sessionId)
        }
    }
}
