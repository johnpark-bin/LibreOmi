package org.libreomi.app.inference

import uniffi.weft.CancelHandle
import uniffi.weft.InferenceFailure
import uniffi.weft.LocalLlmReply
import uniffi.weft.LocalLlmRequest
import uniffi.weft.OnDevice
import uniffi.weft.SttSinkHandle
import uniffi.weft.SttStream

/** 받은 모델이 없는 앱. */
object NoInference : OnDevice {
    override fun openStt(model: String, language: String, sink: SttSinkHandle, diarizeLive: Boolean): SttStream =
        throw InferenceFailure.ModelMissing()

    override fun complete(model: String, request: LocalLlmRequest, cancel: CancelHandle): LocalLlmReply =
        throw InferenceFailure.ModelMissing()

    override fun maxInputChars(model: String) = 4_000u
    override fun hasLlm(model: String) = false
}
