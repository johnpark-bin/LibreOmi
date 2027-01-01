# UniFFI 바인딩은 JNA가 리플렉션으로 찾는다.
-dontwarn java.awt.**
-keep class com.sun.jna.** { *; }
-keep class uniffi.** { *; }

# 온디바이스: 네이티브 코드가 클래스와 필드를 이름으로 찾는다.
-keep class com.k2fsa.sherpa.onnx.** { *; }
-keep class com.google.ai.edge.litertlm.** { *; }
-keep class org.libreomi.app.inference.LlamaLlmBridge { native <methods>; }
