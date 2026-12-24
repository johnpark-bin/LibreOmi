# UniFFI 바인딩은 JNA가 리플렉션으로 찾는다.
-dontwarn java.awt.**
-keep class com.sun.jna.** { *; }
-keep class uniffi.** { *; }
