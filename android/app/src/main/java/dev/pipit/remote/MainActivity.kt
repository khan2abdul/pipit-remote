package dev.pipit.remote

import android.Manifest
import android.app.Activity
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.SurfaceTexture
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Surface
import android.view.TextureView
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.delay

private val Ink = Color(0xFF0B0F12)
private val SurfaceColor = Color(0xFF12181D)
private val Surface2 = Color(0xFF182128)
private val BorderColor = Color(0xFF26333C)
private val TextColor = Color(0xFFE9F0F4)
private val Muted = Color(0xFF9BABB6)
private val Faint = Color(0xFF7F909C)
private val Accent = Color(0xFF7BD88F)
private val AccentInk = Color(0xFF07130B)
private val Danger = Color(0xFFFF7B7B)
private val SessionBg = Color(0xFF05080A)

private val PipitColors = darkColorScheme(
    primary = Accent,
    onPrimary = AccentInk,
    background = Ink,
    onBackground = TextColor,
    surface = SurfaceColor,
    onSurface = TextColor,
    surfaceVariant = Surface2,
    onSurfaceVariant = Muted,
    outline = BorderColor,
    error = Danger,
    onError = Color(0xFF1D0606),
)

private enum class Screen {
    Welcome,
    Pair,
    Connecting,
    Success,
    Session,
    Settings,
    Error,
}

private class Listener(
    private val main: Handler,
    private val pairPendingHandler: () -> Unit,
    private val pairSuccessHandler: (String, String) -> Unit,
    private val authOkHandler: () -> Unit,
    private val videoConfigHandler: (VideoConfig) -> Unit,
    private val frameHandler: (ByteArray) -> Unit,
    private val remoteErrorHandler: (String, String, Boolean) -> Unit,
    private val closedHandler: (String) -> Unit,
) : PipitClient.Listener {
    override fun onPairPending() {
        main.post { pairPendingHandler() }
    }

    override fun onPairSuccess(deviceId: String, fullPinHex: String) {
        main.post { pairSuccessHandler(deviceId, fullPinHex) }
    }

    override fun onAuthOk() {
        main.post { authOkHandler() }
    }

    override fun onVideoConfig(config: VideoConfig) {
        main.post { videoConfigHandler(config) }
    }

    override fun onFrame(data: ByteArray) {
        frameHandler(data)
    }

    override fun onRemoteError(code: String, message: String, retryable: Boolean) {
        main.post { remoteErrorHandler(code, message, retryable) }
    }

    override fun onClosed(reason: String) {
        main.post { closedHandler(reason) }
    }
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        setContent {
            MaterialTheme(colorScheme = PipitColors) {
                PipitApp()
            }
        }
    }
}

@Composable
private fun PipitApp() {
    val context = LocalContext.current
    val activity = context as? Activity
    val storage = remember { PipitStorage(context) }
    val main = remember { Handler(Looper.getMainLooper()) }

    var saved by remember { mutableStateOf(storage.load()) }
    var screen by remember { mutableStateOf(Screen.Welcome) }
    var client by remember { mutableStateOf<PipitClient?>(null) }
    var videoConfig by remember { mutableStateOf<VideoConfig?>(null) }
    var lastFrameAt by remember { mutableStateOf(0L) }
    var surface by remember { mutableStateOf<Surface?>(null) }
    var errorTitle by remember { mutableStateOf("Something went wrong") }
    var errorMessage by remember { mutableStateOf("") }
    var connectingStep by remember { mutableStateOf("Checking certificate") }
    var reconnecting by remember { mutableStateOf(false) }
    var reconnectRequested by remember { mutableStateOf(false) }
    var reconnectAttempt by remember { mutableStateOf(0) }

    var host by remember { mutableStateOf(saved?.host ?: "") }
    var port by remember { mutableStateOf("8443") }
    var code by remember { mutableStateOf("") }
    var fingerprint by remember { mutableStateOf("") }
    var deviceName by remember { mutableStateOf(Build.MODEL) }
    var pairError by remember { mutableStateOf<String?>(null) }
    var scanning by remember { mutableStateOf(false) }
    var resumeRequested by remember { mutableStateOf(false) }
    val cameraPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            scanning = true
        } else {
            pairError = "Camera permission is needed to scan the QR code."
        }
    }

    val decoder = remember {
        VideoDecoder { message ->
            main.post {
                errorTitle = "Video error"
                errorMessage = message
                screen = Screen.Error
            }
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            decoder.stop()
            client?.disconnect()
        }
    }

    LaunchedEffect(screen) {
        if (screen == Screen.Session) {
            activity?.window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            activity?.window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_START &&
                screen == Screen.Error &&
                errorTitle == "Session paused" &&
                saved != null
            ) {
                resumeRequested = true
            }
            if (event == Lifecycle.Event.ON_STOP) {
                when (screen) {
                    Screen.Session -> {
                        client?.sendSessionEnd("app backgrounded")
                        client = null
                        reconnecting = false
                        reconnectRequested = false
                        errorTitle = "Session paused"
                        errorMessage = "Tap Reconnect to resume."
                        screen = Screen.Error
                    }

                    Screen.Connecting -> {
                        client?.disconnect()
                        client = null
                        reconnecting = false
                        reconnectRequested = false
                        errorTitle = "Session paused"
                        errorMessage = "Tap Reconnect to resume."
                        screen = Screen.Error
                    }

                    else -> {}
                }
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    fun requestReconnect() {
        if (screen != Screen.Session) return
        reconnecting = true
        client?.disconnect()
        client = null
        decoder.stop()
        reconnectRequested = true
    }

    fun makeClient(): PipitClient = PipitClient(
        Listener(
            main = main,
            pairPendingHandler = { connectingStep = "Waiting for desktop approval" },
            pairSuccessHandler = { deviceId, fullPin ->
                val desktop = SavedDesktop(
                    host = host.trim(),
                    port = port.toIntOrNull() ?: 8443,
                    deviceName = deviceName.trim().ifBlank { "Android phone" },
                    deviceId = deviceId,
                    pinHex = fullPin,
                )
                storage.save(desktop)
                saved = desktop
                screen = Screen.Success
            },
            authOkHandler = {
                if (!lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
                    client?.sendSessionEnd("app backgrounded")
                    client = null
                    videoConfig = null
                    reconnecting = false
                    reconnectRequested = false
                    errorTitle = "Session paused"
                    errorMessage = "Tap Reconnect to resume."
                    screen = Screen.Error
                } else {
                    videoConfig = null
                    reconnecting = false
                    reconnectRequested = false
                    reconnectAttempt = 0
                    screen = Screen.Session
                }
            },
            videoConfigHandler = { config -> videoConfig = config },
            frameHandler = { data ->
                lastFrameAt = SystemClock.elapsedRealtime()
                decoder.submit(data)
            },
            remoteErrorHandler = { codeValue, message, _ ->
                val terminal = codeValue in setOf(
                    "locked_out",
                    "auth_failed",
                    "not_paired",
                    "bad_version",
                    "protocol_mismatch",
                    "pairing_closed",
                    "bad_code",
                    "pair_failed",
                    "bad_message",
                    "portal_denied",
                    "video_error",
                    "bad_host",
                )
                if (screen == Screen.Session && !terminal) {
                    requestReconnect()
                } else {
                    client?.disconnect()
                    client = null
                    reconnecting = false
                    reconnectRequested = false
                    errorTitle = errorTitle(codeValue)
                    errorMessage = message
                    screen = Screen.Error
                }
            },
            closedHandler = { reason ->
                if (screen == Screen.Session) {
                    client?.disconnect()
                    client = null
                    reconnecting = false
                    reconnectRequested = false
                    errorTitle = "Desktop ended the session"
                    errorMessage = reason.ifBlank { "The desktop user pressed Disconnect." }
                    screen = Screen.Error
                }
            },
        ),
    )

    fun startAuth(desktop: SavedDesktop, keepSession: Boolean = false) {
        connectingStep = "Checking certificate"
        videoConfig = null
        if (!keepSession) {
            screen = Screen.Connecting
        }
        reconnecting = keepSession
        val next = makeClient()
        client = next
        next.authenticate(desktop.host, desktop.port, desktop.deviceId, desktop.pinHex)
    }

    LaunchedEffect(screen) {
        if (screen != Screen.Session) return@LaunchedEffect
        while (true) {
            kotlinx.coroutines.delay(5_000)
            val stats = decoder.takeStats()
            val activeClient = client ?: continue
            activeClient.sendMessage(
                StatsReport(
                    decodedFps = stats.decodedFrames / 5,
                    p95FrameMs = stats.p95FrameMs,
                    droppedFrames = stats.droppedFrames,
                ),
            )
        }
    }

    LaunchedEffect(screen, videoConfig) {
        if (screen != Screen.Session || videoConfig == null) return@LaunchedEffect
        val startedAt = SystemClock.elapsedRealtime()
        lastFrameAt = 0L
        while (true) {
            delay(1_000)
            val now = SystemClock.elapsedRealtime()
            val last = lastFrameAt
            val stalled = if (last == 0L) {
                now - startedAt > 7_000L
            } else {
                now - last > 7_000L
            }
            if (stalled) {
                client?.sendSessionEnd("no video frames")
                client = null
                reconnecting = false
                reconnectRequested = false
                errorTitle = "No video from desktop"
                errorMessage = "The desktop connected but sent no video frames for 7 seconds. On Fedora, run `pipit logs` and check the encoder error."
                screen = Screen.Error
                break
            }
        }
    }

    LaunchedEffect(reconnectRequested, screen) {
        if (screen == Screen.Session && reconnectRequested) {
            val desktop = saved ?: return@LaunchedEffect
            val delayMs = when (reconnectAttempt) {
                0 -> 300L
                1 -> 1000L
                2 -> 2000L
                3 -> 4000L
                4 -> 8000L
                else -> 15000L
            }
            delay(delayMs)
            if (screen == Screen.Session && reconnectRequested) {
                reconnectRequested = false
                reconnectAttempt += 1
                if (client == null) {
                    startAuth(desktop, keepSession = true)
                }
            }
        }
    }

    val connectivity = remember { context.getSystemService(ConnectivityManager::class.java) }
    DisposableEffect(lifecycleOwner, screen, connectivity) {
        val cm = connectivity
        if (screen != Screen.Session || cm == null) {
            onDispose { }
        } else {
            var first = true
            var current: Network? = null
            val callback = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    main.post {
                        if (first) {
                            first = false
                            current = network
                        } else if (current != network) {
                            current = network
                            requestReconnect()
                        }
                    }
                }

                override fun onLost(network: Network) {
                    main.post {
                        if (network == current) {
                            current = null
                            requestReconnect()
                        }
                    }
                }
            }
            try {
                cm.registerDefaultNetworkCallback(callback)
            } catch (_: Exception) {
            }
            onDispose {
                try {
                    cm.unregisterNetworkCallback(callback)
                } catch (_: Exception) {
                }
            }
        }
    }

    LaunchedEffect(resumeRequested, screen) {
        if (resumeRequested && screen == Screen.Error && saved != null) {
            resumeRequested = false
            startAuth(saved!!)
        }
    }

    fun startPair(payload: PairPayload? = null) {
        val targetHost = payload?.host ?: host.trim()
        val targetPortText = payload?.port?.toString() ?: port
        val targetCode = payload?.code ?: code
        val targetFingerprint = payload?.fingerprint ?: fingerprint
        val cleanFingerprint = targetFingerprint.filter { it.isDigit() || it.lowercaseChar() in 'a'..'f' }
        val cleanCode = targetCode.filter { it.isDigit() }
        if (targetHost.isBlank() || cleanCode.length != 6 || cleanFingerprint.length != 16) {
            pairError = "Enter the host, 6-digit code, and 16-character fingerprint."
            return
        }
        host = targetHost
        port = targetPortText
        code = targetCode
        fingerprint = targetFingerprint
        pairError = null
        connectingStep = "Checking certificate"
        screen = Screen.Connecting
        val next = makeClient()
        client = next
        next.pair(
            host = targetHost.trim(),
            port = targetPortText.toIntOrNull() ?: 8443,
            code = cleanCode,
            deviceName = deviceName.trim().ifBlank { "Android phone" },
            fingerprintPrefix = cleanFingerprint,
        )
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Ink)
            .windowInsetsPadding(WindowInsets.safeDrawing),
    ) {
        when (screen) {
            Screen.Welcome -> WelcomeScreen(
                saved = saved,
                onPair = { screen = Screen.Pair },
                onOpen = { saved?.let(::startAuth) },
            )

            Screen.Pair -> PairScreen(
                host = host,
                port = port,
                code = code,
                fingerprint = fingerprint,
                deviceName = deviceName,
                error = pairError,
                onHost = { host = it },
                onPort = { port = it },
                onCode = { code = it.take(7) },
                onFingerprint = { fingerprint = it },
                onDeviceName = { deviceName = it },
                onBack = { screen = Screen.Welcome },
                onSubmit = { startPair() },
                onScan = {
                    if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                        scanning = true
                    } else {
                        cameraPermission.launch(Manifest.permission.CAMERA)
                    }
                },
            )

            Screen.Connecting -> ConnectingScreen(
                step = connectingStep,
                host = host,
                onCancel = {
                    client?.disconnect()
                    client = null
                    screen = Screen.Pair
                },
            )

            Screen.Success -> SuccessScreen(
                saved = saved,
                onOpen = { saved?.let(::startAuth) },
                onDone = { screen = Screen.Welcome },
            )

            Screen.Session -> SessionScreen(
                host = saved?.host ?: "desktop",
                config = videoConfig,
                reconnecting = reconnecting,
                onSurface = { surface = it },
                onSend = { message -> client?.sendMessage(message) },
                onDisconnect = {
                    client?.sendSessionEnd("user disconnected")
                    client = null
                    reconnecting = false
                    reconnectRequested = false
                    errorTitle = "Session ended"
                    errorMessage = "You disconnected from the desktop."
                    screen = Screen.Error
                },
                decodeError = null,
            )

            Screen.Settings -> SettingsScreen(
                saved = saved,
                onBack = { screen = Screen.Welcome },
                onUnpair = {
                    client?.disconnect()
                    client = null
                    storage.clear()
                    DeviceKey.delete()
                    saved = null
                    screen = Screen.Welcome
                },
            )

            Screen.Error -> ErrorScreen(
                title = errorTitle,
                message = errorMessage,
                hasDesktop = saved != null,
                onReconnect = { saved?.let(::startAuth) },
                onPair = { screen = Screen.Pair },
                onSettings = { screen = Screen.Settings },
            )
        }
    }

    if (scanning) {
        QrScannerDialog(
            onPayload = { payload ->
                scanning = false
                startPair(payload)
            },
            onClose = { scanning = false },
        )
    }

    LaunchedEffect(videoConfig, surface, screen) {
        if (screen == Screen.Session && videoConfig != null && surface != null) {
            decoder.configure(videoConfig!!.width, videoConfig!!.height, surface)
        } else if (screen != Screen.Session || surface == null) {
            decoder.stop()
        }
    }
}

@Composable
private fun BrandMark(size: Int = 46) {
    Box(
        modifier = Modifier
            .size(size.dp)
            .clip(RoundedCornerShape((size * 0.3f).dp))
            .background(Accent),
        contentAlignment = Alignment.Center,
    ) {
        Text("P", color = AccentInk, fontWeight = FontWeight.ExtraBold, fontSize = (size * 0.55f).sp)
    }
}

@Composable
private fun Pill(text: String, color: Color = Muted, background: Color = Surface2) {
    Box(
        modifier = Modifier
            .clip(CircleShape)
            .background(background)
            .border(1.dp, BorderColor, CircleShape)
            .padding(horizontal = 10.dp, vertical = 6.dp),
    ) {
        Text(text, color = color, fontSize = 11.sp, fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun PrimaryButton(text: String, onClick: () -> Unit, enabled: Boolean = true) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = Modifier.fillMaxWidth().height(48.dp),
        shape = RoundedCornerShape(14.dp),
        colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = AccentInk),
    ) {
        Text(text, fontWeight = FontWeight.Bold, fontSize = 14.sp)
    }
}

@Composable
private fun SecondaryButton(text: String, onClick: () -> Unit) {
    OutlinedButton(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().height(48.dp),
        shape = RoundedCornerShape(14.dp),
        border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor),
        colors = ButtonDefaults.outlinedButtonColors(contentColor = TextColor),
    ) {
        Text(text, fontWeight = FontWeight.Bold, fontSize = 14.sp)
    }
}

@Composable
private fun BackButton(onClick: () -> Unit) {
    OutlinedButton(
        onClick = onClick,
        modifier = Modifier.size(40.dp),
        shape = RoundedCornerShape(12.dp),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(0.dp),
        border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor),
        colors = ButtonDefaults.outlinedButtonColors(contentColor = TextColor),
    ) {
        Text("←", fontSize = 20.sp)
    }
}

@Composable
private fun WelcomeScreen(saved: SavedDesktop?, onPair: () -> Unit, onOpen: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(horizontal = 24.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Spacer(Modifier.height(10.dp))
            BrandMark()
            Text("PIPIT REMOTE", color = Accent, fontSize = 11.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.sp)
            Text(
                "Your Fedora desktop, on your phone.",
                color = TextColor,
                fontSize = 32.sp,
                lineHeight = 35.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.fillMaxWidth(0.82f),
            )
            Text(
                "Pair once. Connect over your private tailnet. No public port.",
                color = Muted,
                fontSize = 14.sp,
                lineHeight = 21.sp,
            )
        }
        Box(
            modifier = Modifier.fillMaxWidth().height(190.dp),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                modifier = Modifier.size(170.dp).clip(CircleShape).border(1.dp, Accent.copy(alpha = 0.35f), CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("▣", color = Accent, fontSize = 36.sp)
                    Text("TAILNET READY", color = Faint, fontSize = 10.sp, letterSpacing = 1.sp)
                }
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (saved != null) {
                PrimaryButton("Open desktop", onOpen)
                SecondaryButton("Pair another desktop", onPair)
            } else {
                PrimaryButton("Pair a desktop", onPair)
                SecondaryButton("How pairing works", onPair)
            }
            Text(
                "No account. No public port. One phone.",
                color = Faint,
                fontSize = 12.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun PipitField(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    keyboardType: KeyboardType = KeyboardType.Text,
    modifier: Modifier = Modifier.fillMaxWidth(),
    mono: Boolean = false,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label, color = Muted) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = keyboardType),
        textStyle = TextStyle(
            color = TextColor,
            fontSize = 15.sp,
            fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default,
        ),
        modifier = modifier,
        shape = RoundedCornerShape(12.dp),
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = Accent,
            unfocusedBorderColor = BorderColor,
            focusedTextColor = TextColor,
            unfocusedTextColor = TextColor,
            cursorColor = Accent,
            focusedContainerColor = Surface2,
            unfocusedContainerColor = Surface2,
        ),
    )
}

@Composable
private fun PairScreen(
    host: String,
    port: String,
    code: String,
    fingerprint: String,
    deviceName: String,
    error: String?,
    onHost: (String) -> Unit,
    onPort: (String) -> Unit,
    onCode: (String) -> Unit,
    onFingerprint: (String) -> Unit,
    onDeviceName: (String) -> Unit,
    onBack: () -> Unit,
    onSubmit: () -> Unit,
    onScan: () -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            BackButton(onBack)
            Text("Pair a desktop", color = TextColor, fontSize = 22.sp, fontWeight = FontWeight.Bold)
        }
        Surface(color = SurfaceColor, shape = RoundedCornerShape(16.dp), border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor)) {
            Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("▣", color = Accent, fontSize = 22.sp)
                Column {
                    Text("Start pairing on your desktop", color = TextColor, fontSize = 13.sp, fontWeight = FontWeight.Bold)
                    Text("Run pipit pair on Fedora. Enter the details below, or scan the QR code.", color = Muted, fontSize = 12.sp, lineHeight = 17.sp)
                }
            }
        }
        if (error != null) {
            Surface(color = Danger.copy(alpha = 0.08f), shape = RoundedCornerShape(12.dp), border = androidx.compose.foundation.BorderStroke(1.dp, Danger.copy(alpha = 0.35f))) {
                Text(error, color = Danger, fontSize = 12.sp, modifier = Modifier.padding(12.dp))
            }
        }
        Text(
            "Enter desktop details",
            color = Muted,
            fontSize = 12.sp,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.padding(start = 4.dp),
        )
        PipitField("Host", host, onHost, mono = true)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            PipitField("Port", port, onPort, KeyboardType.Number, Modifier.weight(1f), mono = true)
            PipitField("Device name", deviceName, onDeviceName, modifier = Modifier.weight(1.35f))
        }
        PipitField("Pairing code", code, onCode, KeyboardType.Number, mono = true)
        PipitField("Fingerprint", fingerprint, onFingerprint, mono = true)
        Text(
            "Use the 16 hex characters shown in the pairing window. Dashes are optional.",
            color = Faint,
            fontSize = 12.sp,
            lineHeight = 17.sp,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
        PrimaryButton("Connect and pair  →", onSubmit)
        Text(
            "or",
            color = Faint,
            fontSize = 12.sp,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        SecondaryButton("Scan QR code", onScan)
    }
}

@Composable
private fun ConnectingScreen(step: String, host: String, onCancel: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(horizontal = 24.dp, vertical = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(40.dp))
        Box(
            modifier = Modifier.size(96.dp).clip(RoundedCornerShape(28.dp)).background(SurfaceColor).border(1.dp, Accent.copy(alpha = 0.35f), RoundedCornerShape(28.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Text("▣", color = Accent, fontSize = 40.sp)
        }
        Spacer(Modifier.height(22.dp))
        Text("Connecting to desktop", color = TextColor, fontSize = 22.sp, fontWeight = FontWeight.Bold)
        Text(host, color = Muted, fontSize = 13.sp, fontFamily = FontFamily.Monospace, modifier = Modifier.padding(top = 6.dp))
        Spacer(Modifier.height(24.dp))
        Surface(color = SurfaceColor, shape = RoundedCornerShape(16.dp), border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor), modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                StepRow("✓", "Checking certificate", true)
                StepRow("2", step, false)
                StepRow("3", "Starting video", false)
            }
        }
        Text("Approve the request in the Pipit window on your desktop.", color = Faint, fontSize = 12.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 16.dp))
        Spacer(Modifier.weight(1f))
        SecondaryButton("Cancel", onCancel)
    }
}

@Composable
private fun StepRow(mark: String, text: String, done: Boolean) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(
            modifier = Modifier.size(24.dp).clip(CircleShape).background(if (done) Accent.copy(alpha = 0.12f) else Surface2).border(1.dp, if (done) Accent.copy(alpha = 0.35f) else BorderColor, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Text(mark, color = if (done) Accent else Muted, fontSize = 11.sp, fontWeight = FontWeight.Bold)
        }
        Text(text, color = if (done) TextColor else Muted, fontSize = 13.sp)
    }
}

@Composable
private fun SuccessScreen(saved: SavedDesktop?, onOpen: () -> Unit, onDone: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(horizontal = 24.dp, vertical = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier.size(78.dp).clip(CircleShape).background(Accent.copy(alpha = 0.11f)).border(1.dp, Accent.copy(alpha = 0.35f), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Text("✓", color = Accent, fontSize = 36.sp, fontWeight = FontWeight.Bold)
        }
        Spacer(Modifier.height(16.dp))
        Text("Desktop paired", color = TextColor, fontSize = 26.sp, fontWeight = FontWeight.Bold)
        Text("${saved?.deviceName ?: "This phone"} is now a trusted device. The certificate pin is stored on this phone.", color = Muted, fontSize = 13.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 8.dp, start = 12.dp, end = 12.dp))
        Spacer(Modifier.height(24.dp))
        Surface(color = SurfaceColor, shape = RoundedCornerShape(16.dp), border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor), modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ValueRow("Desktop", saved?.host ?: "desktop")
                ValueRow("Host", "${saved?.host}:${saved?.port}")
                ValueRow("Fingerprint", saved?.pinHex?.take(16)?.chunked(4)?.joinToString("-") ?: "")
                ValueRow("Protocol", "v1 · TLS 1.3")
            }
        }
        Spacer(Modifier.weight(1f))
        PrimaryButton("Open desktop  →", onOpen)
        Spacer(Modifier.height(10.dp))
        SecondaryButton("Done", onDone)
    }
}

@Composable
private fun ValueRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, color = Faint, fontSize = 12.sp)
        Text(value, color = TextColor, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
    }
}

@Composable
private fun SessionScreen(
    host: String,
    config: VideoConfig?,
    reconnecting: Boolean,
    onSurface: (Surface?) -> Unit,
    onDisconnect: () -> Unit,
    onSend: (WireMessage) -> Unit,
    decodeError: String?,
) {
    val activity = LocalContext.current as? Activity
    val configuration = LocalConfiguration.current
    val density = LocalDensity.current
    val isLandscape = configuration.orientation == Configuration.ORIENTATION_LANDSCAPE

    var toolsOpen by remember { mutableStateOf(false) }
    var keyboardOpen by remember { mutableStateOf(false) }
    var qualityOpen by remember { mutableStateOf(false) }
    var quality by remember { mutableStateOf("Auto") }
    var shiftLock by remember { mutableStateOf(false) }
    var layer by remember { mutableStateOf(0) }
    var ctrl by remember { mutableStateOf(false) }
    var alt by remember { mutableStateOf(false) }
    var shift by remember { mutableStateOf(false) }
    var meta by remember { mutableStateOf(false) }
    var feedback by remember { mutableStateOf("") }
    val zoomState = remember { mutableStateOf(1f) }
    val panState = remember { mutableStateOf(Offset.Zero) }
    val videoSizeState = remember { mutableStateOf(Offset(1f, 1f)) }
    var lastPointer by remember { mutableStateOf(0.5 to 0.5) }

    LaunchedEffect(configuration.orientation) {
        zoomState.value = 1f
        panState.value = Offset.Zero
    }

    fun sendKey(keycode: Int, needsShift: Boolean = false, label: String? = null) {
        val mods = mutableListOf<Int>()
        if (ctrl) mods.add(KeyMap.LEFTCTRL)
        if (alt) mods.add(KeyMap.LEFTALT)
        if (meta) mods.add(KeyMap.LEFTMETA)
        if (shift || needsShift) mods.add(KeyMap.LEFTSHIFT)
        for (modifier in mods) onSend(InputKey(modifier, "down"))
        onSend(InputKey(keycode, "down"))
        onSend(InputKey(keycode, "up"))
        for (modifier in mods.asReversed()) onSend(InputKey(modifier, "up"))
        ctrl = false
        alt = false
        shift = false
        meta = false
        if (label != null) feedback = "Sent: $label"
    }

    fun sendChar(char: Char) {
        val stroke = KeyMap.strokeFor(char)
        if (stroke == null) {
            feedback = "Not supported in v1"
            return
        }
        val label = when (char) {
            ' ' -> "space"
            '\n' -> "enter"
            else -> char.toString()
        }
        sendKey(stroke.keycode, stroke.needsShift, label)
    }

    fun selectQuality(name: String) {
        quality = name
        qualityOpen = false
        val (fps, bitrate) = when (name) {
            "Low" -> 10 to 1000
            "Medium" -> 15 to 2500
            "High" -> 30 to 5000
            else -> 15 to 2500
        }
        onSend(QualityRequest(fps, bitrate))
        feedback = "Quality: $name"
    }

    fun sendRightClick() {
        onSend(InputPointer(lastPointer.first, lastPointer.second))
        onSend(InputButton("right", "down"))
        onSend(InputButton("right", "up"))
        feedback = "Right click"
    }

    fun setTransform(newZoom: Float, newPan: Offset) {
        val size = videoSizeState.value
        val clamped = newZoom.coerceIn(1f, 3f)
        zoomState.value = clamped
        panState.value = if (clamped <= 1.01f) {
            Offset.Zero
        } else {
            clampPan(newPan, clamped, size.x, size.y)
        }
    }

    fun rotate() {
        activity?.requestedOrientation = if (isLandscape) {
            ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        } else {
            ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        }
    }

    Box(Modifier.fillMaxSize().background(SessionBg).clipToBounds()) {
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val ratio = config?.let { it.width.toFloat() / it.height.toFloat() } ?: (16f / 9f)
            val videoWdp: androidx.compose.ui.unit.Dp
            val videoHdp: androidx.compose.ui.unit.Dp
            if (maxWidth / maxHeight > ratio) {
                val height = maxHeight
                videoHdp = height
                videoWdp = height * ratio
            } else {
                val width = maxWidth
                videoWdp = width
                videoHdp = width / ratio
            }
            val videoPx = with(density) { Offset(videoWdp.toPx(), videoHdp.toPx()) }
            SideEffect {
                if (videoSizeState.value != videoPx) {
                    videoSizeState.value = videoPx
                }
            }
            Box(
                modifier = Modifier
                    .align(Alignment.Center)
                    .size(videoWdp, videoHdp)
                    .graphicsLayer {
                        scaleX = zoomState.value
                        scaleY = zoomState.value
                        translationX = panState.value.x
                        translationY = panState.value.y
                    },
            ) {
                AndroidView(
                    modifier = Modifier.fillMaxSize(),
                    factory = { context ->
                        TextureView(context).apply {
                            surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                                private var current: Surface? = null

                                override fun onSurfaceTextureAvailable(st: SurfaceTexture, width: Int, height: Int) {
                                    val next = Surface(st)
                                    current = next
                                    onSurface(next)
                                }

                                override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, width: Int, height: Int) = Unit

                                override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean {
                                    current = null
                                    onSurface(null)
                                    return true
                                }

                                override fun onSurfaceTextureUpdated(st: SurfaceTexture) = Unit
                            }
                        }
                    },
                )
            }
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .remoteTouch(
                        enabled = !toolsOpen && !keyboardOpen && !reconnecting,
                        zoomState = zoomState,
                        panState = panState,
                        videoSizeState = videoSizeState,
                        onTransform = { z, p -> setTransform(z, p) },
                        onPointer = { x, y ->
                            lastPointer = x to y
                            onSend(InputPointer(x, y))
                        },
                        onButton = { button, down -> onSend(InputButton(button, if (down) "down" else "up")) },
                        onScroll = { dx, dy -> onSend(InputScroll(dx, dy)) },
                    ),
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth().align(Alignment.TopCenter).padding(14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Pill(
                if (reconnecting) "Reconnecting…" else "● Live · $host",
                if (reconnecting) Muted else Accent,
                Ink.copy(alpha = 0.78f),
            )
            val zoom = zoomState.value
            val statsText = buildString {
                append(config?.let { "${it.fps} fps · ${it.bitrateKbps / 1000.0} Mbps" } ?: "Connecting")
                if (zoom > 1.01f) append(" · %.1fx".format(zoom))
            }
            Pill(statsText, Muted, Ink.copy(alpha = 0.78f))
        }
        Column(
            modifier = Modifier.fillMaxWidth().align(Alignment.BottomCenter).padding(12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            decodeError?.let { Text(it, color = Danger, fontSize = 12.sp) }
            when {
                keyboardOpen -> KeyboardSheet(
                    layer = layer,
                    shift = shiftLock,
                    feedback = feedback,
                    onShift = {
                        shiftLock = !shiftLock
                        feedback = if (shiftLock) "Shift on" else "Shift off"
                    },
                    onLayer = { layer = 1 - layer },
                    onChar = ::sendChar,
                    onKey = { code, label -> sendKey(code, label = label) },
                    onClose = {
                        keyboardOpen = false
                        shiftLock = false
                        feedback = ""
                    },
                )

                toolsOpen -> {
                    if (qualityOpen) {
                        QualityMenu(current = quality, onSelect = ::selectQuality)
                    }
                    SessionToolbar(
                        ctrl = ctrl,
                        alt = alt,
                        shift = shift,
                        meta = meta,
                        quality = quality,
                        zoom = zoomState.value,
                        feedback = feedback,
                        onKeys = {
                            toolsOpen = false
                            keyboardOpen = true
                            shiftLock = false
                            qualityOpen = false
                        },
                        onCtrl = { ctrl = !ctrl },
                        onAlt = { alt = !alt },
                        onShift = { shift = !shift },
                        onMeta = { meta = !meta },
                        onKey = { code, label -> sendKey(code, label = label) },
                        onRightClick = ::sendRightClick,
                        onQuality = { qualityOpen = !qualityOpen },
                        onZoomIn = { setTransform(zoomState.value + 0.25f, panState.value) },
                        onZoomOut = { setTransform(zoomState.value - 0.25f, panState.value) },
                        onFit = { setTransform(1f, Offset.Zero) },
                        onRotate = ::rotate,
                        onEnd = onDisconnect,
                        onCollapse = {
                            toolsOpen = false
                            qualityOpen = false
                            ctrl = false
                            alt = false
                            shift = false
                            meta = false
                        },
                    )
                }

                else -> {
                    Text("Tap the handle to open tools", color = Faint, fontSize = 11.sp)
                    OutlinedButton(
                        onClick = {
                            toolsOpen = true
                            feedback = ""
                        },
                        modifier = Modifier.height(40.dp),
                        shape = RoundedCornerShape(12.dp),
                        border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor),
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = TextColor),
                    ) {
                        Text("Tools", fontWeight = FontWeight.Bold, fontSize = 13.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun CompactKey(
    label: String,
    active: Boolean,
    modifier: Modifier = Modifier,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val color = when {
        danger -> Danger
        active -> Accent
        else -> TextColor
    }
    OutlinedButton(
        onClick = onClick,
        modifier = modifier.height(42.dp),
        shape = RoundedCornerShape(10.dp),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(0.dp),
        border = androidx.compose.foundation.BorderStroke(
            1.dp,
            when {
                danger -> Danger.copy(alpha = 0.4f)
                active -> Accent.copy(alpha = 0.6f)
                else -> BorderColor
            },
        ),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = if (active) Accent.copy(alpha = 0.15f) else Surface2,
            contentColor = color,
        ),
    ) {
        Text(label, fontSize = 11.sp, fontWeight = FontWeight.Bold, maxLines = 1)
    }
}

@Composable
private fun SessionToolbar(
    ctrl: Boolean,
    alt: Boolean,
    shift: Boolean,
    meta: Boolean,
    quality: String,
    zoom: Float,
    feedback: String,
    onKeys: () -> Unit,
    onCtrl: () -> Unit,
    onAlt: () -> Unit,
    onShift: () -> Unit,
    onMeta: () -> Unit,
    onKey: (Int, String) -> Unit,
    onRightClick: () -> Unit,
    onQuality: () -> Unit,
    onZoomIn: () -> Unit,
    onZoomOut: () -> Unit,
    onFit: () -> Unit,
    onRotate: () -> Unit,
    onEnd: () -> Unit,
    onCollapse: () -> Unit,
) {
    Surface(
        color = SurfaceColor,
        shape = RoundedCornerShape(16.dp),
        border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                CompactKey("Keys", false, Modifier.weight(1f), onClick = onKeys)
                CompactKey("Ctrl", ctrl, Modifier.weight(1f), onClick = onCtrl)
                CompactKey("Alt", alt, Modifier.weight(1f), onClick = onAlt)
                CompactKey("Shift", shift, Modifier.weight(1f), onClick = onShift)
                CompactKey("Super", meta, Modifier.weight(1f), onClick = onMeta)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                CompactKey("Esc", false, Modifier.weight(1f)) { onKey(KeyMap.ESC, "esc") }
                CompactKey("Tab", false, Modifier.weight(1f)) { onKey(KeyMap.TAB, "tab") }
                CompactKey("Enter", false, Modifier.weight(1f)) { onKey(KeyMap.ENTER, "enter") }
                CompactKey("⌫", false, Modifier.weight(1f)) { onKey(KeyMap.BACKSPACE, "backspace") }
                CompactKey("R.Click", false, Modifier.weight(1.2f), onClick = onRightClick)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                CompactKey("Quality · $quality", false, Modifier.weight(1.6f), onClick = onQuality)
                CompactKey("−", zoom <= 1.01f, Modifier.weight(0.7f), onClick = onZoomOut)
                CompactKey("+", zoom >= 2.99f, Modifier.weight(0.7f), onClick = onZoomIn)
                CompactKey("Fit", zoom <= 1.01f, Modifier.weight(0.9f), onClick = onFit)
                CompactKey("Rotate", false, Modifier.weight(1.2f), onClick = onRotate)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                CompactKey("End", false, Modifier.weight(1f), danger = true, onClick = onEnd)
                CompactKey("Close", false, Modifier.weight(1f), onClick = onCollapse)
            }
            if (feedback.isNotEmpty()) {
                Text(feedback, color = Muted, fontSize = 11.sp)
            }
        }
    }
}

@Composable
private fun QualityMenu(current: String, onSelect: (String) -> Unit) {
    Surface(
        color = SurfaceColor,
        shape = RoundedCornerShape(14.dp),
        border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(Modifier.padding(8.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            listOf("Auto", "Low", "Medium", "High").forEach { name ->
                CompactKey(name, name == current, Modifier.weight(1f)) { onSelect(name) }
            }
        }
    }
}

@Composable
private fun KeyboardSheet(
    layer: Int,
    shift: Boolean,
    feedback: String,
    onShift: () -> Unit,
    onLayer: () -> Unit,
    onChar: (Char) -> Unit,
    onKey: (Int, String) -> Unit,
    onClose: () -> Unit,
) {
    val rows: List<List<String>> = if (layer == 0) {
        listOf(
            "qwertyuiop".map { it.toString() },
            "asdfghjkl".map { it.toString() },
            "zxcvbnm".map { it.toString() },
        )
    } else {
        listOf(
            "1234567890".map { it.toString() },
            listOf("-", "/", ":", ";", "(", ")", "$", "&", "@", "\""),
            listOf(".", ",", "?", "!", "'", "~", "_", "+", "=", "*"),
        )
    }
    Surface(
        color = SurfaceColor,
        shape = RoundedCornerShape(16.dp),
        border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    if (feedback.isNotEmpty()) feedback else "ASCII keyboard · US layout",
                    color = if (feedback == "Not supported in v1") Danger else Muted,
                    fontSize = 11.sp,
                    modifier = Modifier.weight(1f),
                )
                TextButton(
                    onClick = onClose,
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                ) {
                    Text("Close", color = Accent, fontSize = 12.sp, fontWeight = FontWeight.Bold)
                }
            }
            rows.forEachIndexed { index, keys ->
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (index == 2) {
                        CompactKey(if (shift) "SHIFT" else "Shift", shift, Modifier.weight(1.4f), onClick = onShift)
                    }
                    keys.forEach { label ->
                        val char = if (layer == 0 && shift) label[0].uppercaseChar() else label[0]
                        CompactKey(
                            label = if (layer == 0 && shift) label.uppercase() else label,
                            active = false,
                            modifier = Modifier.weight(1f),
                        ) { onChar(char) }
                    }
                    if (index == 2) {
                        CompactKey("⌫", false, Modifier.weight(1.4f)) { onKey(KeyMap.BACKSPACE, "backspace") }
                    }
                }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                CompactKey(if (layer == 0) "123" else "ABC", false, Modifier.weight(1.2f), onClick = onLayer)
                CompactKey("Space", false, Modifier.weight(3f)) { onChar(' ') }
                CompactKey("Esc", false, Modifier.weight(1f)) { onKey(KeyMap.ESC, "esc") }
                CompactKey("Enter", false, Modifier.weight(1.2f)) { onKey(KeyMap.ENTER, "enter") }
            }
        }
    }
}

@Composable
private fun SettingsScreen(saved: SavedDesktop?, onBack: () -> Unit, onUnpair: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            BackButton(onBack)
            Text("Settings", color = TextColor, fontSize = 22.sp, fontWeight = FontWeight.Bold)
        }
        Surface(color = SurfaceColor, shape = RoundedCornerShape(16.dp), border = androidx.compose.foundation.BorderStroke(1.dp, BorderColor), modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ValueRow("Desktop", saved?.host ?: "Not paired")
                ValueRow("Host", "${saved?.host}:${saved?.port}")
                ValueRow("Fingerprint", saved?.pinHex?.take(16)?.chunked(4)?.joinToString("-") ?: "—")
                ValueRow("Device", saved?.deviceName ?: "—")
            }
        }
        OutlinedButton(
            onClick = onUnpair,
            modifier = Modifier.fillMaxWidth().height(46.dp),
            shape = RoundedCornerShape(14.dp),
            border = androidx.compose.foundation.BorderStroke(1.dp, Danger.copy(alpha = 0.35f)),
            colors = ButtonDefaults.outlinedButtonColors(contentColor = Danger),
        ) {
            Text("Unpair this phone", fontWeight = FontWeight.Bold)
        }
        Text("Pipit Remote 0.1.0 · protocol 1", color = Faint, fontSize = 12.sp, modifier = Modifier.fillMaxWidth(), textAlign = TextAlign.Center)
    }
}

@Composable
private fun ErrorScreen(
    title: String,
    message: String,
    hasDesktop: Boolean,
    onReconnect: () -> Unit,
    onPair: () -> Unit,
    onSettings: () -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxSize().padding(horizontal = 24.dp, vertical = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier.size(78.dp).clip(CircleShape).background(Danger.copy(alpha = 0.08f)).border(1.dp, Danger.copy(alpha = 0.28f), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Text("!", color = Danger, fontSize = 34.sp, fontWeight = FontWeight.Bold)
        }
        Spacer(Modifier.height(16.dp))
        Text(title, color = TextColor, fontSize = 24.sp, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
        Text(message, color = Muted, fontSize = 13.sp, lineHeight = 20.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 10.dp, start = 10.dp, end = 10.dp))
        Spacer(Modifier.weight(1f))
        if (hasDesktop) {
            PrimaryButton("Reconnect", onReconnect)
            Spacer(Modifier.height(10.dp))
        } else {
            PrimaryButton("Pair a desktop", onPair)
            Spacer(Modifier.height(10.dp))
        }
        SecondaryButton("Settings", onSettings)
        Spacer(Modifier.height(10.dp))
        TextButton(onClick = onPair) {
            Text("Back to pairing", color = Muted, fontSize = 13.sp)
        }
    }
}
