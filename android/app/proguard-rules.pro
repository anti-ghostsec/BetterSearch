# The JNI bridge looks these up by name.
-keep class app.bettersearch.Native { *; }
# rustls-platform-verifier calls into its Java part by name from Rust.
-keep class org.rustls.platformverifier.** { *; }
# kotlinx.serialization
-keepclassmembers @kotlinx.serialization.Serializable class app.bettersearch.** {
    *** Companion;
    kotlinx.serialization.KSerializer serializer(...);
}
