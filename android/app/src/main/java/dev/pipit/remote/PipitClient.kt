package dev.pipit.remote

import kotlinx.serialization.encodeToString
import okhttp3.ConnectionSpec
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.TlsVersion
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.security.cert.X509Certificate
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSession
import javax.net.ssl.X509TrustManager

class PipitClient(private val listener: Listener) {
    interface Listener {
        fun onPairPending()
        fun onPairSuccess(deviceId: String, fullPinHex: String)
        fun onAuthOk()
        fun onVideoConfig(config: VideoConfig)
        fun onFrame(data: ByteArray)
        fun onRemoteError(code: String, message: String, retryable: Boolean)
        fun onClosed(reason: String)
    }

    private var socket: WebSocket? = null
    private var trust: PinnedTrustManager? = null
    private var pendingPair: PairBegin? = null
    private var pendingAuthDeviceId: String? = null
    private var intentionalClose = false
    private var currentFrameId = -1
    private var currentChunkCount = 0
    private var currentChunks: Array<ByteArray?> = emptyArray()
    private var currentReceived = 0
    private var httpClient: OkHttpClient? = null
    private var pinger: ScheduledExecutorService? = null

    @Volatile
    private var lastReceivedMs = 0L

    fun pair(host: String, port: Int, code: String, deviceName: String, fingerprintPrefix: String) {
        disconnect()
        pendingPair = PairBegin(
            code = code,
            deviceName = deviceName,
            pubkey = DeviceKey.base64Url(DeviceKey.publicKeyDer()),
        )
        pendingAuthDeviceId = null
        trust = PinnedTrustManager(fingerprintPrefix, prefixOnly = true)
        open(host, port)
    }

    fun authenticate(host: String, port: Int, deviceId: String, fullPinHex: String) {
        disconnect()
        pendingPair = null
        pendingAuthDeviceId = deviceId
        trust = PinnedTrustManager(fullPinHex, prefixOnly = false)
        open(host, port)
    }

    fun disconnect() {
        intentionalClose = true
        socket?.close(1000, "client disconnect")
        socket = null
        closeResources()
        resetFrame()
    }

    fun sendSessionEnd(reason: String) {
        intentionalClose = true
        send(SessionEnd(reason))
        socket?.close(1000, "session end")
        socket = null
        closeResources()
    }

    private fun closeResources() {
        pinger?.shutdownNow()
        pinger = null
        httpClient?.dispatcher?.executorService?.shutdown()
        httpClient?.connectionPool?.evictAll()
        httpClient = null
    }

    private fun failConnection(message: String) {
        if (intentionalClose) return
        intentionalClose = true
        pinger?.shutdownNow()
        pinger = null
        socket?.cancel()
        socket = null
        listener.onRemoteError("connection_failed", message, true)
    }

    private fun open(host: String, port: Int) {
        intentionalClose = false
        val trustManager = trust ?: return
        val sslContext = SSLContext.getInstance("TLS").apply {
            init(null, arrayOf<X509TrustManager>(trustManager), null)
        }
        val client = OkHttpClient.Builder()
            .sslSocketFactory(sslContext.socketFactory, trustManager)
            .hostnameVerifier(PinHostnameVerifier(trustManager))
            .connectionSpecs(
                listOf(
                    ConnectionSpec.Builder(ConnectionSpec.RESTRICTED_TLS)
                        .tlsVersions(TlsVersion.TLS_1_3)
                        .build(),
                ),
            )
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .build()
        httpClient = client
        lastReceivedMs = System.currentTimeMillis()
        val request = try {
            Request.Builder().url("wss://$host:$port/ws").build()
        } catch (_: IllegalArgumentException) {
            listener.onRemoteError("bad_host", "Invalid desktop address", false)
            return
        }
        val webSocket = client.newWebSocket(
            request,
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    lastReceivedMs = System.currentTimeMillis()
                    send(Hello())
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    lastReceivedMs = System.currentTimeMillis()
                    val message = try {
                        PipitJson.decodeFromString<WireMessage>(text)
                    } catch (error: Exception) {
                        listener.onRemoteError("bad_message", error.message ?: "bad message", false)
                        return
                    }
                    handle(message)
                }

                override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                    lastReceivedMs = System.currentTimeMillis()
                    handleChunk(bytes.toByteArray())
                }

                override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                    webSocket.close(1000, null)
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    if (intentionalClose) return
                    intentionalClose = true
                    pinger?.shutdownNow()
                    pinger = null
                    socket = null
                    listener.onRemoteError(
                        "connection_failed",
                        reason.ifBlank { "Connection closed" },
                        true,
                    )
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    if (intentionalClose) return
                    intentionalClose = true
                    pinger?.shutdownNow()
                    pinger = null
                    socket = null
                    listener.onRemoteError(
                        "connection_failed",
                        t.message ?: "Connection failed",
                        true,
                    )
                }
            },
        )
        socket = webSocket
        val scheduler = Executors.newSingleThreadScheduledExecutor { runnable ->
            Thread(runnable, "pipit-heartbeat").apply { isDaemon = true }
        }
        pinger = scheduler
        scheduler.scheduleAtFixedRate({
            if (intentionalClose) return@scheduleAtFixedRate
            if (System.currentTimeMillis() - lastReceivedMs > 15_000L) {
                failConnection("Connection timed out")
            } else {
                send(Ping(System.currentTimeMillis()))
            }
        }, 5, 5, TimeUnit.SECONDS)
    }

    private fun handle(message: WireMessage) {
        when (message) {
            is HelloOk -> {
                pendingPair?.let { send(it) }
                pendingAuthDeviceId?.let { send(AuthBegin(it)) }
            }

            is PairPending -> listener.onPairPending()

            is PairResult -> {
                val deviceId = message.deviceId
                if (message.ok && deviceId != null) {
                    listener.onPairSuccess(deviceId, trust?.lastPinHex ?: "")
                } else {
                    listener.onRemoteError("pair_failed", message.reason ?: "Pairing failed", false)
                }
            }

            is AuthChallenge -> {
                val signature = DeviceKey.signNonce(message.nonce)
                send(AuthProof(DeviceKey.base64Url(signature)))
            }

            is AuthOk -> listener.onAuthOk()

            is VideoConfig -> {
                resetFrame()
                listener.onVideoConfig(message)
            }

            is ErrorMessage -> listener.onRemoteError(message.code, message.message, message.retryable)

            is Ping -> send(Pong(message.ts))

            is SessionEnd -> listener.onClosed(message.reason)

            else -> Unit
        }
    }

    fun sendMessage(message: WireMessage) {
        send(message)
    }

    private fun send(message: WireMessage) {
        val text = PipitJson.encodeToString(WireMessage.serializer(), message)
        socket?.send(text)
    }

    private fun handleChunk(bytes: ByteArray) {
        if (bytes.size < 20) return
        val buffer = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        val magic = ByteArray(4).also { buffer.get(it) }
        if (!magic.contentEquals(byteArrayOf('P'.code.toByte(), 'I'.code.toByte(), 'T'.code.toByte(), '1'.code.toByte()))) {
            return
        }
        val version = buffer.get().toInt() and 0xff
        if (version != 1) return
        buffer.get()
        val headerLen = buffer.getShort().toInt() and 0xffff
        if (headerLen != 20) return
        val frameId = buffer.int
        val chunkIndex = buffer.short.toInt() and 0xffff
        val chunkCount = buffer.short.toInt() and 0xffff
        val payloadLen = buffer.int
        if (chunkCount !in 1..64 || chunkIndex >= chunkCount) return
        if (payloadLen < 0 || payloadLen != bytes.size - 20) return
        if (frameId != currentFrameId || chunkCount != currentChunkCount) {
            currentFrameId = frameId
            currentChunkCount = chunkCount
            currentChunks = arrayOfNulls(chunkCount)
            currentReceived = 0
        }
        if (currentChunks[chunkIndex] != null) return
        currentChunks[chunkIndex] = bytes.copyOfRange(20, bytes.size)
        currentReceived += 1
        if (currentReceived == currentChunkCount) {
            val size = currentChunks.sumOf { it?.size ?: 0 }
            val frame = ByteArray(size)
            var offset = 0
            for (chunk in currentChunks) {
                val part = chunk ?: return
                part.copyInto(frame, offset)
                offset += part.size
            }
            listener.onFrame(frame)
            resetFrame()
        }
    }

    private fun resetFrame() {
        currentFrameId = -1
        currentChunkCount = 0
        currentChunks = emptyArray()
        currentReceived = 0
    }
}

class PinnedTrustManager(
    expected: String,
    private val prefixOnly: Boolean,
) : X509TrustManager {
    private val expectedHex = expected.filter { it.isDigit() || it.lowercaseChar() in 'a'..'f' }.uppercase()

    @Volatile
    var lastPinHex: String? = null
        private set

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        throw java.security.cert.CertificateException("client certificates are not accepted")
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val certificate = chain?.firstOrNull()
            ?: throw java.security.cert.CertificateException("no server certificate")
        val pin = sha256Hex(certificate.encoded)
        val matches = if (prefixOnly) pin.startsWith(expectedHex) else pin == expectedHex
        if (!matches) {
            throw java.security.cert.CertificateException("certificate pin mismatch")
        }
        lastPinHex = pin
    }

    fun matches(encoded: ByteArray): Boolean {
        val pin = sha256Hex(encoded)
        return if (prefixOnly) pin.startsWith(expectedHex) else pin == expectedHex
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

class PinHostnameVerifier(private val trust: PinnedTrustManager) : HostnameVerifier {
    override fun verify(hostname: String?, session: SSLSession?): Boolean {
        val certificate = session?.peerCertificates?.firstOrNull() as? X509Certificate ?: return false
        return trust.matches(certificate.encoded)
    }
}

fun sha256Hex(bytes: ByteArray): String =
    MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02X".format(it) }
