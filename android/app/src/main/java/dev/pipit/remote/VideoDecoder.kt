package dev.pipit.remote

import android.media.MediaCodec
import android.media.MediaFormat
import android.view.Surface
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class DecoderStats(
    val decodedFrames: Int,
    val droppedFrames: Int,
    val p95FrameMs: Int,
)

class VideoDecoder(private val onError: (String) -> Unit) {
    private val queue = LinkedBlockingQueue<ByteArray>(MAX_QUEUE)
    private val latencyLock = Any()
    private val latencies = IntArray(256)
    private var latencyCount = 0
    private var latencyNext = 0
    private val decodedFrames = AtomicInteger(0)
    private val droppedFrames = AtomicInteger(0)
    @Volatile
    private var droppingToKeyframe = false
    private var width = 0
    private var height = 0
    private var surface: Surface? = null
    @Volatile
    private var running = false
    private var thread: Thread? = null

    @Synchronized
    fun configure(width: Int, height: Int, surface: Surface?) {
        stopLocked()
        this.width = width
        this.height = height
        this.surface = surface
        startLocked()
    }

    @Synchronized
    fun setSurface(surface: Surface?) {
        this.surface = surface
        if (surface == null) {
            stopLocked()
        } else {
            startLocked()
        }
    }

    @Synchronized
    fun submit(frame: ByteArray) {
        if (!running) return
        if (droppingToKeyframe) {
            if (!isKeyframe(frame)) {
                droppedFrames.incrementAndGet()
                return
            }
            droppingToKeyframe = false
            queue.clear()
            queue.offer(frame)
            return
        }
        if (!queue.offer(frame)) {
            droppedFrames.addAndGet(queue.size)
            queue.clear()
            if (isKeyframe(frame)) {
                queue.offer(frame)
            } else {
                droppedFrames.incrementAndGet()
                droppingToKeyframe = true
            }
        }
    }

    @Synchronized
    fun stop() {
        stopLocked()
    }

    fun takeStats(): DecoderStats {
        val decoded = decodedFrames.getAndSet(0)
        val dropped = droppedFrames.getAndSet(0)
        var p95 = 0
        synchronized(latencyLock) {
            if (latencyCount > 0) {
                val sorted = latencies.copyOf(latencyCount).also { it.sort() }
                p95 = sorted[((latencyCount - 1) * 95) / 100]
            }
            latencyCount = 0
            latencyNext = 0
        }
        return DecoderStats(decoded, dropped, p95)
    }

    private fun recordLatency(ms: Int) {
        synchronized(latencyLock) {
            latencies[latencyNext] = ms
            latencyNext = (latencyNext + 1) % latencies.size
            if (latencyCount < latencies.size) latencyCount += 1
        }
    }

    private fun startLocked() {
        val currentSurface = surface ?: return
        if (width <= 0 || height <= 0 || running) return
        val frameWidth = width
        val frameHeight = height
        running = true
        val worker = Thread({ decodeLoop(frameWidth, frameHeight, currentSurface) }, "pipit-video")
        worker.isDaemon = true
        thread = worker
        worker.start()
    }

    private fun stopLocked() {
        running = false
        droppingToKeyframe = false
        queue.clear()
        val old = thread
        thread = null
        if (old != null && old != Thread.currentThread()) {
            old.interrupt()
            try {
                old.join(1000)
            } catch (_: InterruptedException) {
            }
        }
    }

    private fun decodeLoop(frameWidth: Int, frameHeight: Int, targetSurface: Surface) {
        var codec: MediaCodec? = null
        try {
            val format = MediaFormat.createVideoFormat("video/avc", frameWidth, frameHeight)
            codec = MediaCodec.createDecoderByType("video/avc")
            codec.configure(format, targetSurface, null, 0)
            codec.start()
            var presentationUs = 0L
            val info = MediaCodec.BufferInfo()
            while (running) {
                val frame = queue.poll(8, TimeUnit.MILLISECONDS)
                var queuedAt = 0L
                if (frame != null) {
                    val inputIndex = codec.dequeueInputBuffer(10_000)
                    if (inputIndex >= 0) {
                        val input = codec.getInputBuffer(inputIndex)
                        if (input != null) {
                            input.clear()
                            input.put(frame)
                            codec.queueInputBuffer(inputIndex, 0, frame.size, presentationUs, 0)
                            presentationUs += 33_333L
                            queuedAt = System.nanoTime()
                        }
                    } else {
                        droppedFrames.incrementAndGet()
                    }
                }
                // Wait briefly for decoded output so frames render as soon as they are ready.
                var outputIndex = codec.dequeueOutputBuffer(info, if (frame != null) 5_000 else 0)
                while (outputIndex >= 0) {
                    codec.releaseOutputBuffer(outputIndex, true)
                    if (queuedAt != 0L) {
                        val ms = ((System.nanoTime() - queuedAt) / 1_000_000L).toInt()
                        recordLatency(ms.coerceAtLeast(0))
                        queuedAt = 0L
                    }
                    decodedFrames.incrementAndGet()
                    outputIndex = codec.dequeueOutputBuffer(info, 0)
                }
            }
        } catch (error: Exception) {
            if (running) {
                onError(error.message ?: "video decode failed")
            }
        } finally {
            running = false
            try {
                codec?.stop()
            } catch (_: Exception) {
            }
            try {
                codec?.release()
            } catch (_: Exception) {
            }
        }
    }
}

private const val MAX_QUEUE = 10

internal fun isKeyframe(data: ByteArray): Boolean {
    var index = 0
    while (index + 3 < data.size) {
        val startLen = when {
            data[index].toInt() == 0 && data[index + 1].toInt() == 0 && data[index + 2].toInt() == 1 -> 3
            data[index].toInt() == 0 && data[index + 1].toInt() == 0 &&
                data[index + 2].toInt() == 0 && data[index + 3].toInt() == 1 -> 4

            else -> {
                index++
                continue
            }
        }
        val nalOffset = index + startLen
        if (nalOffset >= data.size) return false
        val type = data[nalOffset].toInt() and 0x1f
        if (type == 5 || type == 7) return true
        index = nalOffset
    }
    return false
}
