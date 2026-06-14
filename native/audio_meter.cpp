#include <audioclient.h>
#include <mmdeviceapi.h>
#include <algorithm>
#include <cmath>
#include <iomanip>
#include <iostream>
#include <thread>
#include <vector>

static float sample_value(const BYTE* data, UINT32 frame, int channel, const WAVEFORMATEX* format) {
    const int channels = format->nChannels;
    if (format->wFormatTag == WAVE_FORMAT_IEEE_FLOAT ||
        (format->wFormatTag == WAVE_FORMAT_EXTENSIBLE && format->wBitsPerSample == 32)) {
        return reinterpret_cast<const float*>(data)[frame * channels + channel];
    }
    if (format->wBitsPerSample == 16) {
        return reinterpret_cast<const short*>(data)[frame * channels + channel] / 32768.0f;
    }
    return 0.0f;
}

static float clamp01(float value) {
    return (std::max)(0.0f, (std::min)(1.0f, value));
}

static float goertzel(const std::vector<float>& samples, float frequency, float sample_rate) {
    const float omega = 2.0f * 3.1415926535f * frequency / sample_rate;
    const float coeff = 2.0f * std::cos(omega);
    float s0 = 0.0f, s1 = 0.0f, s2 = 0.0f;
    for (float sample : samples) {
        s0 = sample + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    return std::sqrt(s1 * s1 + s2 * s2 - coeff * s1 * s2) / samples.size();
}

int main() {
    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return 1;

    IMMDeviceEnumerator* enumerator = nullptr;
    IMMDevice* device = nullptr;
    IAudioClient* client = nullptr;
    IAudioCaptureClient* capture = nullptr;
    WAVEFORMATEX* format = nullptr;

    HRESULT result = CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
        __uuidof(IMMDeviceEnumerator), reinterpret_cast<void**>(&enumerator));
    if (SUCCEEDED(result)) result = enumerator->GetDefaultAudioEndpoint(eRender, eConsole, &device);
    if (SUCCEEDED(result)) result = device->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
        reinterpret_cast<void**>(&client));
    if (SUCCEEDED(result)) result = client->GetMixFormat(&format);
    if (SUCCEEDED(result)) result = client->Initialize(AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK, 0, 0, format, nullptr);
    if (SUCCEEDED(result)) result = client->GetService(__uuidof(IAudioCaptureClient),
        reinterpret_cast<void**>(&capture));
    if (SUCCEEDED(result)) result = client->Start();
    if (FAILED(result)) {
        std::cerr << "Audio loopback unavailable.\n";
        return 2;
    }

    std::cout << "READY AUDIO BANDS channels=" << format->nChannels
              << " rate=" << format->nSamplesPerSec << "\n"
              << std::fixed << std::setprecision(4);
    std::cout.flush();
    float peak = 0.0f, left = 0.0f, right = 0.0f;
    double center_energy = 0.0, side_energy = 0.0;
    std::vector<float> samples;
    std::vector<float> left_samples;
    std::vector<float> right_samples;
    samples.reserve(2048);
    left_samples.reserve(2048);
    right_samples.reserve(2048);
    const float frequencies[8]{60, 120, 250, 500, 1000, 2200, 4800, 9000};
    const float gains[8]{22, 18, 14, 12, 11, 12, 15, 20};

    while (true) {
        UINT32 packet = 0;
        if (FAILED(capture->GetNextPacketSize(&packet))) break;
        while (packet > 0) {
            BYTE* data = nullptr;
            UINT32 frames = 0;
            DWORD flags = 0;
            if (FAILED(capture->GetBuffer(&data, &frames, &flags, nullptr, nullptr))) return 3;
            if (!(flags & AUDCLNT_BUFFERFLAGS_SILENT)) {
                for (UINT32 frame = 0; frame < frames; ++frame) {
                    const float l = sample_value(data, frame, 0, format);
                    const float r = sample_value(data, frame, format->nChannels > 1 ? 1 : 0, format);
                    const float mono = (l + r) * 0.5f;
                    const float side = (l - r) * 0.5f;
                    peak = (std::max)(peak, std::fabs(mono));
                    left = (std::max)(left, std::fabs(l));
                    right = (std::max)(right, std::fabs(r));
                    center_energy += mono * mono;
                    side_energy += side * side;
                    samples.push_back(mono);
                    left_samples.push_back(l);
                    right_samples.push_back(r);
                }
            } else {
                samples.insert(samples.end(), frames, 0.0f);
                left_samples.insert(left_samples.end(), frames, 0.0f);
                right_samples.insert(right_samples.end(), frames, 0.0f);
            }
            capture->ReleaseBuffer(frames);
            capture->GetNextPacketSize(&packet);
        }

        if (samples.size() >= 1024) {
            std::cout << peak << ',' << left << ',' << right;
            for (int band = 0; band < 8; ++band)
                std::cout << ',' << clamp01(goertzel(samples, frequencies[band], static_cast<float>(format->nSamplesPerSec)) * gains[band]);
            const float center_rms = static_cast<float>(std::sqrt(center_energy / samples.size()));
            const float side_rms = static_cast<float>(std::sqrt(side_energy / samples.size()));
            const auto spectral_pan = [&](float frequency) {
                const float l = goertzel(left_samples, frequency, static_cast<float>(format->nSamplesPerSec));
                const float r = goertzel(right_samples, frequency, static_cast<float>(format->nSamplesPerSec));
                return l + r > 0.000001f ? r / (l + r) : 0.5f;
            };
            const float coherence = center_rms / (center_rms + side_rms + 0.000001f);
            const float crest = peak / (center_rms * 4.0f + 0.000001f);
            std::cout << ',' << clamp01(center_rms * 5.0f)
                      << ',' << clamp01(side_rms * 7.0f)
                      << ',' << clamp01(spectral_pan(120.0f))
                      << ',' << clamp01(spectral_pan(1000.0f))
                      << ',' << clamp01(spectral_pan(4800.0f))
                      << ',' << clamp01(coherence)
                      << ',' << clamp01(crest);
            std::cout << '\n';
            std::cout.flush();
            peak = left = right = 0.0f;
            samples.clear();
            left_samples.clear();
            right_samples.clear();
            center_energy = side_energy = 0.0;
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }

    client->Stop();
    CoTaskMemFree(format);
    capture->Release();
    client->Release();
    device->Release();
    enumerator->Release();
    CoUninitialize();
    return 0;
}
