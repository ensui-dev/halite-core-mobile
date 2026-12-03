# UniFFI's bindings and JNA find classes and fields by name: keep them in apps that shrink.
-keep class dev.ensui.halite.core.** { *; }
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
