package org.libreomi.app.inference

import uniffi.libreomi.CancelHandle
import uniffi.libreomi.InferenceFailure
import uniffi.libreomi.LocalLlmReply
import uniffi.libreomi.LocalLlmRequest
import uniffi.libreomi.OnDevice
import uniffi.libreomi.SttSinkHandle
import uniffi.libreomi.SttStream

/** 받은 모델이 없는 앱. */
object NoInference : OnDevice {
    override fun openStt(model: String, language: String, sink: SttSinkHandle): SttStream =
        throw InferenceFailure.ModelMissing()

    override fun complete(model: String, request: LocalLlmRequest, cancel: CancelHandle): LocalLlmReply =
        throw InferenceFailure.ModelMissing()

    override fun maxInputChars(model: String) = 4_000u
    override fun hasLlm(model: String) = false
}
