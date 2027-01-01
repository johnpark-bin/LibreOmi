/*
 * libweft_llama.so를 RTLD_LOCAL로 지연 로드하는 초소형 C JNI 브리지.
 *
 * - ggml_/llama_ 심볼이 프로세스 전역 심볼 공간으로 새지 않도록 RTLD_LOCAL을 강제한다.
 * - Modified UTF-8(CESU-8) 크래시를 피하기 위해 문자열은 UTF-8 byte[]로 주고받는다.
 * - 외부에는 JNI 진입점 2개만 노출한다(-fvisibility=hidden).
 */

#include <dlfcn.h>
#include <jni.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef uint8_t (*weft_cancel_fn)(const void *ctx);

typedef char *(*weft_complete_fn)(
    const char *model_path,
    const char *system,
    const char *user,
    uint32_t max_tokens,
    uint32_t context_size,
    uint32_t threads,
    uint8_t disable_thinking,
    weft_cancel_fn cancel_cb,
    const void *cancel_ctx,
    char **out_err
);
typedef void (*weft_unload_fn)(void);
typedef void (*weft_free_string_fn)(char *ptr);

static pthread_mutex_t g_lib_lock = PTHREAD_MUTEX_INITIALIZER;
static void *g_handle = NULL;
static weft_complete_fn g_complete = NULL;
static weft_unload_fn g_unload = NULL;
static weft_free_string_fn g_free_string = NULL;

struct cancel_state {
    JNIEnv *env;
    jobject supplier;
    jmethodID get_as_boolean;
};

static uint8_t cancel_callback(const void *ctx) {
    const struct cancel_state *state = (const struct cancel_state *)ctx;
    jboolean cancelled;
    if (state == NULL || state->env == NULL || state->supplier == NULL ||
        state->get_as_boolean == NULL) {
        return 0;
    }
    cancelled = (*state->env)->CallBooleanMethod(
        state->env, state->supplier, state->get_as_boolean);
    if ((*state->env)->ExceptionCheck(state->env)) {
        (*state->env)->ExceptionClear(state->env);
        return 1;
    }
    return cancelled ? 1 : 0;
}

static jstring make_utf8_jstring(JNIEnv *env, const char *utf8) {
    size_t len;
    jbyteArray bytes;
    jclass string_cls;
    jmethodID ctor;
    jstring charset;
    jstring result;

    if (utf8 == NULL) {
        return NULL;
    }
    len = strlen(utf8);
    if (len > (size_t)INT32_MAX) {
        return (*env)->NewStringUTF(env, "error message too long");
    }
    bytes = (*env)->NewByteArray(env, (jsize)len);
    if (bytes == NULL) {
        return NULL;
    }
    if (len > 0) {
        (*env)->SetByteArrayRegion(env, bytes, 0, (jsize)len, (const jbyte *)utf8);
    }
    string_cls = (*env)->FindClass(env, "java/lang/String");
    if (string_cls == NULL) {
        (*env)->DeleteLocalRef(env, bytes);
        return NULL;
    }
    ctor = (*env)->GetMethodID(env, string_cls, "<init>", "([BLjava/lang/String;)V");
    charset = (*env)->NewStringUTF(env, "UTF-8");
    if (ctor == NULL || charset == NULL) {
        if (charset != NULL) {
            (*env)->DeleteLocalRef(env, charset);
        }
        (*env)->DeleteLocalRef(env, string_cls);
        (*env)->DeleteLocalRef(env, bytes);
        return NULL;
    }
    result = (jstring)(*env)->NewObject(env, string_cls, ctor, bytes, charset);
    (*env)->DeleteLocalRef(env, charset);
    (*env)->DeleteLocalRef(env, string_cls);
    (*env)->DeleteLocalRef(env, bytes);
    return result;
}

static void throw_utf8(JNIEnv *env, const char *cls_name, const char *utf8_msg, const char *fallback) {
    jclass cls;
    jmethodID ctor;
    jstring msg;
    jthrowable ex;

    if ((*env)->ExceptionCheck(env)) {
        return;
    }
    cls = (*env)->FindClass(env, cls_name);
    if (cls == NULL) {
        return;
    }
    ctor = (*env)->GetMethodID(env, cls, "<init>", "(Ljava/lang/String;)V");
    if (ctor == NULL) {
        (*env)->ExceptionClear(env);
        (*env)->ThrowNew(env, cls, fallback);
        (*env)->DeleteLocalRef(env, cls);
        return;
    }
    msg = make_utf8_jstring(env, utf8_msg != NULL ? utf8_msg : fallback);
    if (msg == NULL || (*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        if (msg != NULL) {
            (*env)->DeleteLocalRef(env, msg);
        }
        (*env)->ThrowNew(env, cls, fallback);
        (*env)->DeleteLocalRef(env, cls);
        return;
    }
    ex = (jthrowable)(*env)->NewObject(env, cls, ctor, msg);
    (*env)->DeleteLocalRef(env, msg);
    if (ex != NULL && !(*env)->ExceptionCheck(env)) {
        (*env)->Throw(env, ex);
        (*env)->DeleteLocalRef(env, ex);
    } else {
        if (ex != NULL) {
            (*env)->DeleteLocalRef(env, ex);
        }
        (*env)->ExceptionClear(env);
        (*env)->ThrowNew(env, cls, fallback);
    }
    (*env)->DeleteLocalRef(env, cls);
}

static int ensure_loaded(JNIEnv *env, weft_complete_fn *out_complete, weft_free_string_fn *out_free) {
    int ok = 0;
    const char *dl_err = NULL;

    pthread_mutex_lock(&g_lib_lock);
    if (g_handle != NULL && g_complete != NULL && g_unload != NULL && g_free_string != NULL) {
        *out_complete = g_complete;
        *out_free = g_free_string;
        pthread_mutex_unlock(&g_lib_lock);
        return 1;
    }

    (void)dlerror();
    void *handle = dlopen("libweft_llama.so", RTLD_NOW | RTLD_LOCAL);
    if (handle == NULL) {
        dl_err = dlerror();
        pthread_mutex_unlock(&g_lib_lock);
        throw_utf8(
            env,
            "java/lang/UnsatisfiedLinkError",
            dl_err != NULL ? dl_err : "failed to dlopen libweft_llama.so",
            "failed to dlopen libweft_llama.so"
        );
        return 0;
    }

    weft_complete_fn complete_fn = (weft_complete_fn)dlsym(handle, "weft_llama_complete");
    weft_unload_fn unload_fn = (weft_unload_fn)dlsym(handle, "weft_llama_unload");
    weft_free_string_fn free_fn = (weft_free_string_fn)dlsym(handle, "weft_llama_free_string");
    if (complete_fn == NULL || unload_fn == NULL || free_fn == NULL) {
        dl_err = dlerror();
        dlclose(handle);
        pthread_mutex_unlock(&g_lib_lock);
        throw_utf8(
            env,
            "java/lang/UnsatisfiedLinkError",
            dl_err != NULL ? dl_err : "missing weft_llama_* symbol",
            "missing weft_llama_* symbol"
        );
        return 0;
    }

    g_handle = handle;
    g_complete = complete_fn;
    g_unload = unload_fn;
    g_free_string = free_fn;
    *out_complete = g_complete;
    *out_free = g_free_string;
    ok = 1;
    pthread_mutex_unlock(&g_lib_lock);
    return ok;
}

static char *copy_jbyte_array_cstr(JNIEnv *env, jbyteArray arr, int forbid_nul) {
    jsize len;
    char *buf;

    if (arr == NULL) {
        buf = (char *)malloc(1);
        if (buf == NULL) {
            throw_utf8(env, "java/lang/OutOfMemoryError", "alloc failed", "alloc failed");
            return NULL;
        }
        buf[0] = '\0';
        return buf;
    }

    len = (*env)->GetArrayLength(env, arr);
    if (len < 0) {
        throw_utf8(env, "java/lang/IllegalArgumentException", "invalid byte array length", "invalid byte array length");
        return NULL;
    }
    buf = (char *)malloc((size_t)len + 1);
    if (buf == NULL) {
        throw_utf8(env, "java/lang/OutOfMemoryError", "alloc failed", "alloc failed");
        return NULL;
    }
    if (len > 0) {
        (*env)->GetByteArrayRegion(env, arr, 0, len, (jbyte *)buf);
        if ((*env)->ExceptionCheck(env)) {
            free(buf);
            return NULL;
        }
        if (forbid_nul && memchr(buf, '\0', (size_t)len) != NULL) {
            free(buf);
            throw_utf8(
                env,
                "java/lang/IllegalArgumentException",
                "embedded NUL byte in input",
                "embedded NUL byte in input"
            );
            return NULL;
        }
    }
    buf[len] = '\0';
    return buf;
}

JNIEXPORT jbyteArray JNICALL
Java_org_libreomi_app_inference_LlamaLlmBridge_nativeComplete(
    JNIEnv *env,
    jobject thiz,
    jbyteArray model_path_utf8,
    jbyteArray system_utf8,
    jbyteArray user_utf8,
    jint max_tokens,
    jint context_size,
    jint threads,
    jboolean disable_thinking,
    jobject cancel_supplier
) {
    weft_complete_fn complete_fn = NULL;
    weft_free_string_fn free_fn = NULL;
    char *model_path = NULL;
    char *system_text = NULL;
    char *user_text = NULL;
    char *err_ptr = NULL;
    char *result_ptr = NULL;
    struct cancel_state cancel = {NULL, NULL, NULL};
    weft_cancel_fn cancel_cb = NULL;
    const void *cancel_ctx = NULL;
    jbyteArray output = NULL;

    (void)thiz;

    if (!ensure_loaded(env, &complete_fn, &free_fn)) {
        return NULL;
    }

    if (model_path_utf8 == NULL || user_utf8 == NULL) {
        throw_utf8(env, "java/lang/IllegalArgumentException", "model path or user prompt is null", "null argument");
        return NULL;
    }

    model_path = copy_jbyte_array_cstr(env, model_path_utf8, 1);
    if (model_path == NULL) {
        goto cleanup;
    }
    system_text = copy_jbyte_array_cstr(env, system_utf8, 1);
    if (system_text == NULL) {
        goto cleanup;
    }
    user_text = copy_jbyte_array_cstr(env, user_utf8, 1);
    if (user_text == NULL) {
        goto cleanup;
    }

    if (cancel_supplier != NULL) {
        jclass supplier_cls = (*env)->GetObjectClass(env, cancel_supplier);
        if (supplier_cls == NULL) {
            goto cleanup;
        }
        jmethodID method = (*env)->GetMethodID(env, supplier_cls, "getAsBoolean", "()Z");
        (*env)->DeleteLocalRef(env, supplier_cls);
        if (method == NULL) {
            goto cleanup;
        }
        cancel.env = env;
        cancel.supplier = cancel_supplier;
        cancel.get_as_boolean = method;
        cancel_cb = cancel_callback;
        cancel_ctx = &cancel;
    }

    result_ptr = complete_fn(
        model_path,
        system_text,
        user_text,
        max_tokens > 0 ? (uint32_t)max_tokens : 0u,
        context_size > 0 ? (uint32_t)context_size : 0u,
        threads > 0 ? (uint32_t)threads : 0u,
        disable_thinking ? 1u : 0u,
        cancel_cb,
        cancel_ctx,
        &err_ptr
    );

    if (result_ptr == NULL) {
        if (err_ptr != NULL && strcmp(err_ptr, "__WEFT_CANCELLED__") == 0) {
            throw_utf8(
                env,
                "java/util/concurrent/CancellationException",
                "__WEFT_CANCELLED__",
                "__WEFT_CANCELLED__"
            );
        } else {
            throw_utf8(
                env,
                "java/lang/RuntimeException",
                err_ptr != NULL ? err_ptr : "weft_llama_complete failed",
                "weft_llama_complete failed"
            );
        }
        goto cleanup;
    }

    size_t out_len = strlen(result_ptr);
    if (out_len > (size_t)INT32_MAX) {
        throw_utf8(env, "java/lang/RuntimeException", "output exceeds byte array limit", "output too large");
        goto cleanup;
    }
    output = (*env)->NewByteArray(env, (jsize)out_len);
    if (output != NULL && out_len > 0) {
        (*env)->SetByteArrayRegion(env, output, 0, (jsize)out_len, (const jbyte *)result_ptr);
    }

cleanup:
    if (result_ptr != NULL) {
        free_fn(result_ptr);
    }
    if (err_ptr != NULL) {
        free_fn(err_ptr);
    }
    free(user_text);
    free(system_text);
    free(model_path);
    return output;
}

JNIEXPORT void JNICALL
Java_org_libreomi_app_inference_LlamaLlmBridge_nativeUnload(JNIEnv *env, jobject thiz) {
    weft_unload_fn unload_fn = NULL;
    (void)env;
    (void)thiz;

    pthread_mutex_lock(&g_lib_lock);
    unload_fn = g_unload;
    pthread_mutex_unlock(&g_lib_lock);

    if (unload_fn != NULL) {
        unload_fn();
    }
}
