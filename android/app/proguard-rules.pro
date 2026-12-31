# Keep kotlinx.serialization generated serializers
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.**
-keepclassmembers class dev.pipit.remote.** {
    *** Companion;
}
-keepclasseswithmembers class dev.pipit.remote.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# Annotations from Tink via androidx.security-crypto are compile-time only.
-dontwarn com.google.errorprone.annotations.**
