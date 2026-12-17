// Deterministic timing-only experiment. No game, DLSS, GPU or measured latency.
#include "frame_scheduler/core.hpp"
#include <iomanip>
#include <iostream>
#include <stdexcept>
#include <vector>

using namespace frame_scheduler;

double percentile(std::vector<double> values, double fraction) {
    if (!std::isfinite(fraction) || fraction <= 0 || fraction > 1)
        throw std::invalid_argument("percentile fraction must be in (0, 1]");
    if (values.empty()) return 0;
    std::sort(values.begin(), values.end());
    return values[static_cast<std::size_t>(std::ceil(fraction * values.size())) - 1];
}

void run(double fps, int multiplier, double jitter, double extra_frames) {
    const double source_period = 1000.0 / fps;
    // Pair interpolation delay plus 1 ms of baseline scheduling slack.
    const TimingConfig config{60, source_period + 1};
    const double period = config.period_ms();
    std::vector<Candidate> arrivals;
    const auto pairs = static_cast<std::size_t>(std::ceil(
        (config.deadline(config.base_delay_ms, 720) + source_period) / source_period));
    for (std::size_t pair = 0; pair < pairs; ++pair) {
        const double a = pair * source_period;
        const double b = (pair + 1) * source_period;
        const double ready = b + ((pair % 9 == 4) ? jitter : 0);
        for (int j = 0; j < multiplier; ++j)
            arrivals.push_back({static_cast<std::uint64_t>(pair * multiplier + j),
                                a + j * source_period / multiplier, ready, j == 0});
    }
    std::stable_sort(arrivals.begin(), arrivals.end(), [](const Candidate& a, const Candidate& b) {
        return a.ready_ms < b.ready_ms;
    });
    FrameBuffer buffer(config, 128);
    buffer.set_fixed_delay(extra_frames * period);
    std::size_t next = 0, misses = 0, longest = 0, streak = 0, overflow = 0, stale = 0;
    std::optional<double> displayed;
    std::vector<double> motion_errors, ages;
    bool monotonic = true;
    // Two seconds of warmup excluded; then ten seconds of unchanged display deadlines.
    for (std::size_t slot = 0; slot < 720; ++slot) {
        const double deadline = config.deadline(config.base_delay_ms, slot);
        while (next < arrivals.size() && arrivals[next].ready_ms <= deadline) {
            const auto size_before = buffer.size();
            if (!buffer.push(arrivals[next])) {
                if (size_before == 128) ++overflow;
                else ++stale;
            }
            ++next;
        }
        const auto decision = buffer.present(deadline, deadline);
        const auto previous = displayed;
        if (decision.selected) {
            if (previous && decision.selected->content_ms <= *previous) monotonic = false;
            displayed = decision.selected->content_ms;
        }
        if (slot < 120) continue;
        if (decision.missed) {
            ++misses;
            longest = std::max(longest, ++streak);
        } else streak = 0;
        if (displayed) ages.push_back(deadline - *displayed);
        if (displayed && previous) motion_errors.push_back(std::abs(*displayed - *previous - period));
    }
    std::cout << "{\"source\":\"synthetic\",\"real_fps\":" << fps
              << ",\"multiplier\":" << multiplier << ",\"jitter_ms\":" << jitter
              << ",\"extra_frames\":" << extra_frames << ",\"display_slots\":600"
              << ",\"misses\":" << misses << ",\"longest_repeat_streak\":" << longest
              << ",\"p95_motion_step_error_ms\":" << percentile(motion_errors, .95)
              << ",\"median_frame_age_ms\":" << percentile(ages, .5)
              << ",\"overflow_rejections\":" << overflow
              << ",\"stale_arrival_rejections\":" << stale
              << ",\"monotonic\":" << (monotonic ? "true" : "false")
              << ",\"measured_pc_latency_ms\":null}";
}

#ifndef FRAME_SCHEDULER_REPLAY_NO_MAIN
int main() {
    try {
        std::cout << std::fixed << std::setprecision(6) << '[';
        bool first = true;
        for (const auto& mode : std::vector<std::pair<double, int>>{{20, 3}, {23, 2}, {30, 2},
                                                                 {35, 3}, {36, 3}, {40, 3}})
            for (double jitter : {0., 5., 10., 20., 40., 100.})
                for (double extra : {0., .5, 1.}) {
                    if (!first) std::cout << ',';
                    first = false;
                    run(mode.first, mode.second, jitter, extra);
                }
        std::cout << "]\n";
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
#endif
