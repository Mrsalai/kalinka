#include "bridge.h"
#include <cassert>
#include <cstdio>

int main() {
    void* core = fs_create(60.0, 0.0, 0.0, 4);
    assert(core);
    assert(fs_push(core, 1, 0.0, 8.0, 0) == 1);
    assert(fs_push(core, 2, 0.0, 8.0, 1) == 1);
    std::uint64_t selected = 99;
    assert(fs_present(core, 0.0, 0.0, &selected) == 0);
    assert(fs_present(core, 10.0, 10.0, &selected) == 1);
    assert(selected == 2); // Ties prefer real; future GPU completions never win.
    assert(fs_present(core, 20.0, 20.0, &selected) == 0);
    fs_destroy(core);
    std::puts("scheduler C ABI: GPU-ready eligibility, real-frame tie and hold passed");
}
