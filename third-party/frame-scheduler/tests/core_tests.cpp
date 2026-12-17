#include "frame_scheduler/core.hpp"
#include <cmath>
#include <cstdlib>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <string>

using namespace frame_scheduler;
int checks = 0;
void require(bool condition, const std::string& message) {
    ++checks;
    if (!condition) throw std::runtime_error(message);
}
void near(double actual, double expected, const std::string& message) {
    require(std::abs(actual - expected) < 1e-8, message);
}
template<class F> void invalid(F action, const std::string& message) {
    bool rejected = false;
    try { action(); } catch (const std::invalid_argument&) { rejected = true; }
    require(rejected, message);
}

int main() {
    try {
        TimingConfig config;
        for (double hz : {60.0, 59.94}) {
            config.target_hz = hz;
            for (std::size_t slot = 0; slot <= 36000; ++slot) {
                const double expected = 123.0 + static_cast<double>(slot) * 1000.0 / hz;
                near(config.deadline(123.0, slot), expected, "absolute deadline drift");
            }
        }
        config = TimingConfig{};
        config.base_delay_ms = 20;
        const Candidate late{1, 80, 101, true};
        const Candidate eligible{2, 78, 99, false};
        const auto decision = select({late, eligible}, config, 100, 100, 0, std::nullopt);
        require(decision.selected && decision.selected->id == 2,
                "closest unfinished candidate must not beat completed alternative");
        near(decision.wanted_ms, 80, "base delay must shift wanted time");
        config = TimingConfig{};
        FrameBuffer buffer(config, 4);
        require(buffer.push({10, 0, 0, true}), "accept first metadata record");
        require(buffer.push({11, config.period_ms(), 0, false}), "accept next record");
        const auto reserve = buffer.coverage(0, 0, 4);
        require(reserve.slots == 2, "two consecutive slots must be covered");
        near(reserve.ms, 2 * config.period_ms(), "coverage milliseconds");
        require(buffer.size() == 2, "coverage must not consume the real buffer");
        require(buffer.present(0, 0).selected->id == 10, "first selected ID");
        require(buffer.present(config.period_ms(), config.period_ms()).selected->id == 11,
                "second selected ID");
        require(buffer.present(2 * config.period_ms(), 2 * config.period_ms()).missed,
                "empty initialized buffer must record a miss");
        FrameBuffer delayed(config, 4);
        delayed.set_fixed_delay(config.period_ms());
        near(delayed.applied_delay_ms(), config.period_ms(), "one-refresh fixed delay applied");
        require(delayed.push({30, 0, 0, true}), "buffer source zero");
        require(delayed.push({31, config.period_ms(), 0, false}), "buffer source one");
        require(delayed.present(config.period_ms(), config.period_ms()).selected->id == 30,
                "fixed delay must change selected content, not physical deadline");
        buffer.reset();
        require(buffer.size() == 0, "reset clears pending metadata");
        require(!buffer.present(100, 100).missed, "reset returns to startup, not a missed initialized slot");
        near(buffer.applied_delay_ms(), 0, "reset clears optional delay");
        require(buffer.push({1, 0, 0, true}), "reset permits new-scene time origin");
        require(buffer.present(120, 120).selected->id == 1, "reset clears last content timestamp");
        invalid([&] { (void)buffer.present(110, 110); }, "backward deadlines rejected");
        invalid([&] { (void)buffer.present(130, 131); }, "cutoff beyond deadline rejected");
        invalid([&] { (void)select({}, TimingConfig{},
            std::numeric_limits<double>::quiet_NaN(), 0, 0, std::nullopt); },
            "NaN scheduling time rejected");
        config.target_hz = 0;
        bool rejected = false;
        try { (void)config.period_ms(); } catch (const std::invalid_argument&) { rejected = true; }
        require(rejected, "zero output rate must be rejected");
        // Additional boundary regressions against the real selector and buffer.
        config = TimingConfig{};
        const double period = config.period_ms();
        const auto tie = select({{5, 95, 0, false}, {6, 105, 0, true}}, config,
                                100, 100, 0, std::nullopt);
        require(tie.selected && tie.selected->id == 6, "real candidate wins an equal-distance tie");
        const auto horizon = select({{7, 100 + period, 0, true}}, config,
                                    100, 100, 0, std::nullopt);
        require(!horizon.selected, "exclude candidates beyond half-refresh future limit");
        const auto monotonic = select({{8, 50, 0, true}, {9, 49, 0, true}}, config,
                                      100, 100, 0, 50);
        require(!monotonic.selected, "exclude equal and older content timestamps");
        const auto old_but_newer_than_displayed = select({{10, 1, 0, true}}, config,
                                                         1000, 1000, 0, 0);
        require(old_but_newer_than_displayed.selected &&
                    old_but_newer_than_displayed.selected->id == 10,
                "no lower age cutoff: old content is eligible if newer than displayed");
        const auto superseded_old = select({{10, 1, 0, true}}, config,
                                           1000, 1000, 0, 1);
        require(!superseded_old.selected, "an old image cannot be selected twice");
        FrameBuffer bounded(config, 2);
        require(bounded.push({1, 0, 0, true}), "bounded first push");
        require(!bounded.push({1, 1, 0, false}), "duplicate ID rejected");
        require(bounded.push({2, 0, 0, false}), "different IDs may share content time");
        require(!bounded.push({3, 1, 0, false}), "overflow rejected without growth");
        require(bounded.size() == 2, "capacity is a hard bound");
        require(bounded.coverage(0, 0, 2).slots == 1, "duplicate timestamps do not inflate reserve");
        FrameBuffer gap(config, 4);
        require(gap.push({1, 0, 0, true}), "gap first");
        require(gap.push({2, 3 * period, 0, false}), "gap later");
        require(gap.push({3, 4 * period, 0, false}), "gap followed by another later record");
        require(gap.coverage(0, 0, 4).slots == 1, "coverage stops at first gap");
        FrameBuffer pending(config, 4);
        require(pending.push({1, 0, 1, true}), "pending first");
        require(pending.coverage(0, 0, 4).slots == 0, "future GPU completion is not reserve");
        require(!pending.present(0, 0).missed, "startup waits without recording a repeated image");
        pending.set_fixed_delay(period);
        require(!pending.present(1, 1).selected, "extra delay cannot make future content eligible");
        FrameBuffer unfinished(config, 4);
        unfinished.set_fixed_delay(period);
        require(unfinished.push({1, 0, 30, true}), "pending fixed-delay record");
        require(!unfinished.present(period, period).selected,
                "fixed delay must not see completion beyond the original cutoff");
        invalid([&] { pending.set_fixed_delay(-1); }, "negative delay rejected");
        invalid([&] { pending.set_fixed_delay(2 * period); }, "two-refresh mode disabled");
        invalid([&] { (void)pending.coverage(10, 0, 5); }, "unbounded coverage rejected");
        invalid([&] { pending.push({2, std::numeric_limits<double>::infinity(), 0, true}); },
                "nonfinite candidate rejected");
        invalid([&] { FrameBuffer zero(config, 0); }, "zero capacity rejected");
        // Ideal timing gates from S17: all candidates already complete.
        struct Ideal { double fps; int multiplier; double peak_error; };
        for (const auto test : {Ideal{20, 3, 0}, Ideal{30, 2, 0},
                                Ideal{30, 3, 5.55555555555556},
                                Ideal{35, 3, 4.76190476190476},
                                Ideal{36, 3, 3.70370370370370}, Ideal{40, 3, 0}}) {
            std::vector<Candidate> candidates;
            const double spacing = 1000.0 / test.fps / test.multiplier;
            for (std::size_t id = 0; id < 1300; ++id)
                candidates.push_back({id, id * spacing, -1000,
                                      id % test.multiplier == 0});
            std::optional<double> last;
            double peak = 0;
            std::size_t real_in_first_second = 0;
            for (std::size_t slot = 0; slot < 600; ++slot) {
                const double deadline = config.deadline(0, slot);
                const auto chosen = select(candidates, config, deadline, deadline, 0, last);
                require(chosen.selected.has_value(), "ideal supplied profile must fill every slot");
                peak = std::max(peak, std::abs(chosen.selected->content_ms - deadline));
                if (slot < 60 && chosen.selected->real) ++real_in_first_second;
                last = chosen.selected->content_ms;
            }
            near(peak, test.peak_error, "ideal timing peak must match plan");
            if (test.fps == 40)
                require(real_in_first_second == 20, "40 FPS at 3x displays 20 real images per second");
        }
        std::cout << "PASS: " << checks << " assertions\n";
    } catch (const std::exception& error) {
        std::cerr << "FAIL: " << error.what() << '\n';
        return EXIT_FAILURE;
    }
}
