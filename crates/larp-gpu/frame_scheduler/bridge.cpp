#include "bridge.h"
#include <frame_scheduler/core.hpp>
#include <memory>

using frame_scheduler::FrameBuffer;
extern "C" {
void* fs_create(double hz, double base, double extra, std::size_t capacity) noexcept {
    try {
        if (capacity == 0 || capacity > 64) return nullptr;
        auto core = std::make_unique<FrameBuffer>(frame_scheduler::TimingConfig{hz, base}, capacity);
        core->set_fixed_delay(extra);
        return core.release();
    } catch (...) { return nullptr; }
}
void fs_destroy(void* core) noexcept { delete static_cast<FrameBuffer*>(core); }
int fs_push(void* core, std::uint64_t id, double content, double ready, int real) noexcept {
    if (!core || (real != 0 && real != 1)) return -1;
    try { return static_cast<FrameBuffer*>(core)->push({id, content, ready, real != 0}) ? 1 : 0; }
    catch (...) { return -1; }
}
int fs_present(void* core, double deadline, double cutoff, std::uint64_t* out_id) noexcept {
    if (!core || !out_id) return -1;
    try {
        auto result = static_cast<FrameBuffer*>(core)->present(deadline, cutoff);
        if (!result.selected) return 0;
        *out_id = result.selected->id;
        return 1;
    } catch (...) { return -1; }
}
int fs_reset(void* core, double extra) noexcept {
    if (!core) return -1;
    try { auto& b = *static_cast<FrameBuffer*>(core); b.reset(); b.set_fixed_delay(extra); return 1; }
    catch (...) { return -1; }
}
}
