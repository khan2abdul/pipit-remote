package dev.pipit.remote

import android.os.Handler
import android.os.Looper
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.ContextCompat
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import java.net.URLDecoder
import java.util.concurrent.Executors

data class PairPayload(
    val host: String,
    val port: Int,
    val code: String,
    val fingerprint: String,
)

object PairQr {
    fun parse(uri: String): PairPayload? {
        val text = uri.trim()
        if (!text.startsWith("pipit://pair?")) return null
        val query = text.substringAfter('?', "")
        val params = HashMap<String, String>()
        for (part in query.split('&')) {
            if (part.isEmpty()) continue
            val key = part.substringBefore('=', "")
            val value = part.substringAfter('=', "")
            params[key] = percentDecode(value)
        }
        val host = params["host"]?.trim().orEmpty()
        if (!validHost(host)) return null
        val port = params["port"]?.toIntOrNull() ?: 8443
        if (port !in 1..65535) return null
        val code = params["code"]?.filter { it.isDigit() } ?: ""
        if (code.length != 6) return null
        val fingerprint = (params["fp"] ?: "")
            .filter { it.isDigit() || it.lowercaseChar() in 'a'..'f' }
            .uppercase()
        if (fingerprint.length != 16) return null
        return PairPayload(host, port, code, fingerprint)
    }

    private fun validHost(host: String): Boolean {
        if (host.isEmpty() || host.length > 253) return false
        if (host.contains(':')) {
            return host.matches(Regex("[0-9A-Fa-f:.]+"))
        }
        if (!host.all { it.isLetterOrDigit() || it == '.' || it == '-' }) return false
        return host.split('.').all { label ->
            label.isNotEmpty() && label.length <= 63 && !label.startsWith('-') && !label.endsWith('-')
        }
    }

    private fun percentDecode(value: String): String =
        try {
            URLDecoder.decode(value, "UTF-8")
        } catch (_: Exception) {
            value
        }
}

internal data class RotatedY(val data: ByteArray, val width: Int, val height: Int)

internal fun rotateY(data: ByteArray, width: Int, height: Int, degrees: Int): RotatedY? {
    if (data.size < width * height || width <= 0 || height <= 0) return null
    val normalized = ((degrees % 360) + 360) % 360
    if (normalized == 0) return RotatedY(data, width, height)
    if (normalized == 180) {
        val out = ByteArray(width * height)
        for (y in 0 until height) {
            for (x in 0 until width) {
                out[(height - 1 - y) * width + (width - 1 - x)] = data[y * width + x]
            }
        }
        return RotatedY(out, width, height)
    }
    val out = ByteArray(width * height)
    val newWidth = height
    val newHeight = width
    for (y in 0 until height) {
        for (x in 0 until width) {
            val value = data[y * width + x]
            if (normalized == 90) {
                val nx = height - 1 - y
                val ny = x
                out[ny * newWidth + nx] = value
            } else {
                val nx = y
                val ny = width - 1 - x
                out[ny * newWidth + nx] = value
            }
        }
    }
    return RotatedY(out, newWidth, newHeight)
}

internal fun decodeQrFrame(data: ByteArray, width: Int, height: Int, rotationDegrees: Int): String? {
    val attempts = listOf(rotationDegrees, (rotationDegrees + 90) % 360)
    for (degrees in attempts) {
        val rotated = rotateY(data, width, height, degrees) ?: continue
        val source = PlanarYUVLuminanceSource(
            rotated.data,
            rotated.width,
            rotated.height,
            0,
            0,
            rotated.width,
            rotated.height,
            false,
        )
        val bitmap = BinaryBitmap(HybridBinarizer(source))
        val reader = MultiFormatReader().apply {
            setHints(
                mapOf(
                    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                    DecodeHintType.TRY_HARDER to true,
                ),
            )
        }
        val text = try {
            reader.decodeWithState(bitmap).text
        } catch (_: Exception) {
            null
        } finally {
            reader.reset()
        }
        if (text != null) return text
    }
    return null
}

@Composable
fun QrScannerDialog(
    onPayload: (PairPayload) -> Unit,
    onClose: () -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val previewView = remember {
        PreviewView(context).apply {
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
        }
    }
    val main = remember { Handler(Looper.getMainLooper()) }
    var error by remember { mutableStateOf<String?>(null) }
    var delivered by remember { mutableStateOf(false) }

    DisposableEffect(Unit) {
        val executor = Executors.newSingleThreadExecutor()
        val future = ProcessCameraProvider.getInstance(context)
        var provider: ProcessCameraProvider? = null
        val listener = Runnable {
            try {
                val cameraProvider = future.get()
                provider = cameraProvider
                val preview = Preview.Builder().build().also {
                    it.setSurfaceProvider(previewView.surfaceProvider)
                }
                val analysis = ImageAnalysis.Builder()
                    .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                    .build()
                analysis.setAnalyzer(executor) { image: ImageProxy ->
                    try {
                        if (!delivered) {
                            val buffer = image.planes[0].buffer
                            val data = ByteArray(buffer.remaining())
                            buffer.get(data)
                            val text = decodeQrFrame(
                                data,
                                image.width,
                                image.height,
                                image.imageInfo.rotationDegrees,
                            )
                            val payload = text?.let(PairQr::parse)
                            if (payload != null) {
                                delivered = true
                                main.post { onPayload(payload) }
                            }
                        }
                    } finally {
                        image.close()
                    }
                }
                cameraProvider.unbindAll()
                cameraProvider.bindToLifecycle(
                    lifecycleOwner,
                    CameraSelector.DEFAULT_BACK_CAMERA,
                    preview,
                    analysis,
                )
            } catch (exception: Exception) {
                main.post { error = exception.message ?: "Camera unavailable" }
            }
        }
        future.addListener(listener, ContextCompat.getMainExecutor(context))
        onDispose {
            provider?.unbindAll()
            executor.shutdown()
        }
    }

    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        Box(Modifier.fillMaxSize().background(Color(0xFF05080A))) {
            AndroidView(factory = { previewView }, modifier = Modifier.fillMaxSize())
            Box(
                modifier = Modifier.fillMaxSize().padding(20.dp),
                contentAlignment = Alignment.TopCenter,
            ) {
                Surface(
                    color = Color(0xCC12181D),
                    shape = RoundedCornerShape(14.dp),
                ) {
                    Text(
                        "Scan the QR code shown by pipit pair or the Pipit window",
                        color = Color(0xFFE9F0F4),
                        fontSize = 13.sp,
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                    )
                }
            }
            Column(
                modifier = Modifier.align(Alignment.BottomCenter).padding(24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                error?.let { Text(it, color = Color(0xFFFF7B7B), fontSize = 13.sp) }
                OutlinedButton(onClick = onClose) {
                    Text("Close", color = Color(0xFFE9F0F4))
                }
            }
        }
    }
}
