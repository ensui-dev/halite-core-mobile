# UniFFI's bindings and JNA find classes and fields by name: keep them in apps that shrink.
-keep class dev.ensui.halite.core.** { *; }
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
# JNA's AWT helpers (Native$AWT) are for desktop Java; Android has no java.awt, and nothing
# here calls them. Without this, an app's release build fails in R8 ("Missing class
# java.awt.Component").
-dontwarn java.awt.**
