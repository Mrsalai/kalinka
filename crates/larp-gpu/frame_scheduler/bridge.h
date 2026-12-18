#pragma once
#include <cstddef>
#include <cstdint>

// C ABI only. No C++ exceptions, containers or references cross this boundary.
extern "C" {
void* fs_create(double hz, double base_delay_ms, double fixed_delay_ms, std::size_t capacity) noexcept;
void fs_destroy(void* core) noexcept;
int fs_push(void* core, std::uint64_t id, double content_ms, double ready_ms, int real) noexcept;
// -1 invalid call; 0 hold; 1 selected, written to out_id. IDs have no sentinel.
int fs_present(void* core, double deadline_ms, double cutoff_ms, std::uint64_t* out_id) noexcept;
int fs_reset(void* core, double fixed_delay_ms) noexcept;
}
