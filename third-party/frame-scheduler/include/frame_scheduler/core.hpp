#pragma once
#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <stdexcept>
#include <vector>

namespace frame_scheduler {
struct TimingConfig {
    double target_hz = 60;
    double base_delay_ms = 0;
    double period_ms() const {
        if (!std::isfinite(target_hz) || target_hz <= 0 ||
            !std::isfinite(base_delay_ms) || base_delay_ms < 0 ||
            !std::isfinite(1000.0 / target_hz) || 1000.0 / target_hz <= 0)
            throw std::invalid_argument("invalid timing configuration");
        return 1000.0 / target_hz;
    }
    double deadline(double start_ms, std::size_t slot) const {
        const auto result = std::fma(static_cast<double>(slot), period_ms(), start_ms);
        if (!std::isfinite(start_ms) || !std::isfinite(result))
            throw std::invalid_argument("nonfinite deadline");
        return result;
    }
};
struct Candidate {
    std::uint64_t id;
    double content_ms;
    double ready_ms;
    bool real;
};
struct Decision {
    std::optional<Candidate> selected;
    double wanted_ms;
};
inline Decision select(const std::vector<Candidate>& candidates, const TimingConfig& config,
                       double deadline_ms, double cutoff_ms, double extra_delay_ms,
                       std::optional<double> last_content_ms) {
    const double period = config.period_ms();
    if (!std::isfinite(deadline_ms) || !std::isfinite(cutoff_ms) || cutoff_ms > deadline_ms ||
        !std::isfinite(extra_delay_ms) || extra_delay_ms < 0 || extra_delay_ms > period ||
        (last_content_ms && !std::isfinite(*last_content_ms)))
        throw std::invalid_argument("invalid selector time or extra delay");
    Decision result{std::nullopt, deadline_ms - config.base_delay_ms - extra_delay_ms};
    if (!std::isfinite(result.wanted_ms) || !std::isfinite(result.wanted_ms + period / 2))
        throw std::invalid_argument("wanted time overflow");
    for (const auto& candidate : candidates) {
        if (!std::isfinite(candidate.content_ms) || !std::isfinite(candidate.ready_ms))
            throw std::invalid_argument("candidate timestamps must be finite");
        if (candidate.ready_ms > cutoff_ms ||
            (last_content_ms && candidate.content_ms <= *last_content_ms) ||
            candidate.content_ms > result.wanted_ms + period / 2) continue;
        const double error = std::abs(candidate.content_ms - result.wanted_ms);
        if (!result.selected || error < std::abs(result.selected->content_ms - result.wanted_ms) ||
            (error == std::abs(result.selected->content_ms - result.wanted_ms) &&
             candidate.real && !result.selected->real)) result.selected = candidate;
    }
    return result;
}
struct Coverage { std::size_t slots = 0; double ms = 0; };
struct Presentation : Decision { bool missed = false; };
class FrameBuffer {
public:
    FrameBuffer(TimingConfig config, std::size_t capacity)
        : config_(config), capacity_(capacity) {
        (void)config_.period_ms();
        if (capacity_ == 0) throw std::invalid_argument("capacity must be positive");
        candidates_.reserve(capacity_);
    }
    bool push(Candidate candidate) {
        if (!std::isfinite(candidate.content_ms) || !std::isfinite(candidate.ready_ms))
            throw std::invalid_argument("candidate timestamps must be finite");
        if (candidates_.size() == capacity_ ||
            (last_content_ms_ && candidate.content_ms <= *last_content_ms_) ||
            std::any_of(candidates_.begin(), candidates_.end(),
                        [&](const Candidate& existing) { return existing.id == candidate.id; }))
            return false;
        candidates_.push_back(candidate);
        return true;
    }
    Coverage coverage(double next_deadline_ms, double now_ms, std::size_t horizon) const {
        if (horizon > capacity_ || !std::isfinite(next_deadline_ms) || !std::isfinite(now_ms) ||
            now_ms > next_deadline_ms)
            throw std::invalid_argument("invalid coverage horizon or time");
        auto previous = last_content_ms_;
        Coverage result;
        for (std::size_t slot = 0; slot < horizon; ++slot) {
            // Freeze readiness at now; future completions are not reserve.
            const auto decision = select(candidates_, config_, config_.deadline(next_deadline_ms, slot),
                                         now_ms, applied_delay_ms_, previous);
            if (!decision.selected) break;
            previous = decision.selected->content_ms;
            ++result.slots;
        }
        result.ms = result.slots * config_.period_ms();
        return result;
    }
    // Configuration-time control. Do not switch abruptly during live playback.
    void set_fixed_delay(double extra_delay_ms) {
        if (!std::isfinite(extra_delay_ms) || extra_delay_ms < 0 ||
            extra_delay_ms > config_.period_ms())
            throw std::invalid_argument("extra delay must be within one refresh");
        applied_delay_ms_ = extra_delay_ms;
    }
    double applied_delay_ms() const { return applied_delay_ms_; }
    void reset() {
        candidates_.clear();
        last_content_ms_.reset();
        last_deadline_ms_.reset();
        applied_delay_ms_ = 0;
    }
    std::size_t size() const { return candidates_.size(); }
    Presentation present(double deadline_ms, double cutoff_ms) {
        if (last_deadline_ms_ && deadline_ms <= *last_deadline_ms_)
            throw std::invalid_argument("deadlines must advance; reset after a timeline change");
        const auto decision = select(candidates_, config_, deadline_ms, cutoff_ms,
                                     applied_delay_ms_, last_content_ms_);
        last_deadline_ms_ = deadline_ms;
        Presentation result{decision, !decision.selected && last_content_ms_.has_value()};
        if (decision.selected) {
            last_content_ms_ = decision.selected->content_ms;
            candidates_.erase(std::remove_if(candidates_.begin(), candidates_.end(),
                [&](const Candidate& candidate) { return candidate.content_ms <= *last_content_ms_; }),
                candidates_.end());
        }
        return result;
    }
private:
    TimingConfig config_;
    std::size_t capacity_;
    std::vector<Candidate> candidates_;
    std::optional<double> last_content_ms_;
    std::optional<double> last_deadline_ms_;
    double applied_delay_ms_ = 0;
};
} // namespace frame_scheduler
