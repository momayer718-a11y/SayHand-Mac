// One signed child per model. No audio device, network client, clipboard,
// model credentials or control API. The only input is framed PCM on stdin.
// Keep all model and decoder work off both AppKit and the microphone thread.
#include "sherpa.h"
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <memory>
#include <pthread/qos.h>
#include <string>

namespace {
constexpr uint32_t kCancel = UINT32_MAX;
constexpr uint32_t kStart = kCancel - 1;
constexpr uint32_t kSamples = 960;  // SayHand's 40 ms, mono, PCM16
constexpr int kRate = 24000;

// Both ends of this private pipe run on the same little-endian Mac. A reply
// is required per message. Empty means no new text or a reset acknowledgement.
bool sendText(const std::string &s) {
    if (s.size() > 65536) return false;
    auto len = static_cast<uint32_t>(s.size());
    return fwrite(&len, sizeof len, 1, stdout) == 1 &&
           (!len || fwrite(s.data(), 1, len, stdout) == len) && fflush(stdout) == 0;
}

using Stream = std::unique_ptr<const SherpaOnnxOnlineStream, decltype(&SherpaOnnxDestroyOnlineStream)>;
using Engine = std::unique_ptr<const SherpaOnnxOnlineRecognizer, decltype(&SherpaOnnxDestroyOnlineRecognizer)>;
using Result = std::unique_ptr<const SherpaOnnxOnlineRecognizerResult, decltype(&SherpaOnnxDestroyOnlineRecognizerResult)>;

int run(bool bilingual) {
    SherpaOnnxOnlineRecognizerConfig config{};
    config.model_config.transducer = {"encoder.int8.onnx", "decoder.onnx", "joiner.int8.onnx"};
    config.model_config.tokens = "tokens.txt";
    config.model_config.num_threads = 1;
    config.model_config.provider = "cpu";
    config.decoding_method = "greedy_search";
    config.blank_penalty = bilingual ? 2.5f : 1.f;
    Engine model(SherpaOnnxCreateOnlineRecognizer(&config), SherpaOnnxDestroyOnlineRecognizer);
    if (!model || !sendText("SH1")) return 2;

    Stream stream(nullptr, SherpaOnnxDestroyOnlineStream);
    // The Mandarin encoder advances in 320 ms steps. A second, short-lived
    // stream offset by half a step can show the first syllable sooner.
    // It shares the model, never supplies a final and never delays flushing.
    Stream draft(nullptr, SherpaOnnxDestroyOnlineStream);
    uint32_t draftSamples = 0;
    auto decode = [&](const Stream &s, bool final) -> std::string {
        bool changed = final;
        while (SherpaOnnxIsOnlineStreamReady(model.get(), s.get())) {
            SherpaOnnxDecodeOnlineStream(model.get(), s.get());
            changed = true;
        }
        if (!changed) return {};
        Result r(SherpaOnnxGetOnlineStreamResult(model.get(), s.get()),
                 SherpaOnnxDestroyOnlineRecognizerResult);
        if (!r || !r->text) throw 6;
        return r->text;
    };
    std::string previous;
    uint32_t n = 0;
    while (fread(&n, sizeof n, 1, stdin) == 1) {
        if (n == kStart || n == kCancel) {
            // Keep latency predictable when the menu-bar app is in the
            // background. The workers block on the pipe between packets.
            pthread_set_qos_class_self_np(n == kStart ? QOS_CLASS_USER_INITIATED : QOS_CLASS_DEFAULT, 0);
            stream.reset(n == kStart ? SherpaOnnxCreateOnlineStream(model.get()) : nullptr);
            draft.reset(n == kStart && !bilingual ? SherpaOnnxCreateOnlineStream(model.get()) : nullptr);
            draftSamples = 0;
            if (draft) {
                static constexpr float prefix[kRate * 160 / 1000]{};
                SherpaOnnxOnlineStreamAcceptWaveform(draft.get(), kRate, prefix, kRate * 160 / 1000);
            }
            previous.clear();
            if ((n == kStart && !stream) || !sendText("")) return 3;
            continue;
        }
        if (!stream || n > kSamples) return 4;
        const bool final = n == 0;
        std::string early;
        if (!final) {
            std::array<int16_t, kSamples> pcm;
            std::array<float, kSamples> data;
            if (fread(pcm.data(), sizeof(pcm[0]), n, stdin) != n) return 5;
            for (uint32_t i = 0; i < n; ++i) data[i] = pcm[i] / 32768.f;
            SherpaOnnxOnlineStreamAcceptWaveform(stream.get(), kRate, data.data(), n);
            if (draft) {
                SherpaOnnxOnlineStreamAcceptWaveform(draft.get(), kRate, data.data(), n);
                early = decode(draft, false);
                draftSamples += n;
                if (draftSamples >= 2 * kRate) draft.reset();
            }
        } else {
            // Feed *zeros*, never more microphone audio. The two encoders
            // have different lookahead. Shorter flushing clips last syllables.
            static constexpr float silence[30720]{};
            SherpaOnnxOnlineStreamAcceptWaveform(stream.get(), kRate, silence,
                                                bilingual ? 30720 : 19200);
            SherpaOnnxOnlineStreamInputFinished(stream.get());
        }
        std::string reply = decode(stream, final);
        if (!final) {
            if (reply.empty()) reply = early;
            if (reply.size() <= previous.size()) reply.clear();
            if (!reply.empty()) previous = reply;
        }
        if (final) {
            stream.reset();
            draft.reset();
            previous.clear();
        }
        if (!sendText(reply)) return 7;
        if (final) pthread_set_qos_class_self_np(QOS_CLASS_DEFAULT, 0);
    }
    return ferror(stdin) ? 8 : 0;
}
}  // namespace

int main(int argc, char **argv) {
    if (argc != 2 || (strcmp(argv[1], "zh") && strcmp(argv[1], "both"))) return 1;
    try {
        return run(!strcmp(argv[1], "both"));
    } catch (...) {
        // The parent falls back to the configured transcriber on EOF.
        return 9;
    }
}
