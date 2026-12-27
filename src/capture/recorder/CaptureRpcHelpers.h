#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureRpcHelpers.h — Plugin_Capture RPC 序列化辅助（保持 PluginEntry.cpp 紧凑）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_RPC_HELPERS_H
#define TOOLS3000_CAPTURE_RPC_HELPERS_H

#include "capture/recorder/ScreenRecorder.h"
#include <nlohmann/json.hpp>

namespace tools3000::capture::rpc_helpers {

inline nlohmann::json serializeEncoderCapabilities(const RecordingEncoderCapabilityReport& ec) {
    return {
        {"hardwareAvailable", ec.hardwareAvailable},
        {"preferredBackend", ec.preferredBackend},
        {"preferredLabel", ec.preferredLabel},
        {"adapterName", ec.adapterName},
        {"adapterVendor", ec.adapterVendor},
        {"nativeD3d11H264", ec.nativeD3d11H264},
        {"nativeD3d11Hevc", ec.nativeD3d11Hevc},
        {"nativeMftNames", ec.nativeMftNames},
        {"ffmpegHardwareCodecs", ec.ffmpegHardwareCodecs},
        {"softwareCodecs", ec.softwareCodecs},
        {"blockedCodecs", ec.blockedCodecs},
        {"diagnosticDetail", ec.diagnosticDetail}
    };
}

inline nlohmann::json serializeRecordingCapabilities(const RecordingCapabilities& capabilities) {
    nlohmann::json backends = nlohmann::json::array();
    for (const auto& backend : capabilities.captureBackends) {
        backends.push_back({
            {"id", backend.id}, {"name", backend.name},
            {"available", backend.available}, {"accelerated", backend.accelerated},
            {"unavailableReason", backend.unavailableReason}
        });
    }
    nlohmann::json encoders = nlohmann::json::array();
    for (const auto& encoder : capabilities.encoders) {
        encoders.push_back({
            {"format", encoder.format}, {"name", encoder.name},
            {"hardware", encoder.hardware}
        });
    }
    nlohmann::json audioDevices = nlohmann::json::array();
    for (const auto& device : capabilities.audioDevices) {
        audioDevices.push_back({
            {"id", device.id}, {"name", device.name},
            {"systemAudio", device.systemAudio},
            {"defaultDevice", device.defaultDevice}
        });
    }
    return {
        {"captureBackends", std::move(backends)},
        {"encoders", std::move(encoders)},
        {"audioDevices", std::move(audioDevices)},
        {"encoderCapabilities", serializeEncoderCapabilities(capabilities.encoderCapabilities)}
    };
}

}  // namespace tools3000::capture::rpc_helpers

#endif  // TOOLS3000_CAPTURE_RPC_HELPERS_H
