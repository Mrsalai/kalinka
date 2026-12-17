#define FRAME_SCHEDULER_REPLAY_NO_MAIN
#include "../tools/replay_synthetic.cpp"
#include <limits>

int main() {
    for (double fraction : {0.0, -0.1, 1.1,
                            std::numeric_limits<double>::quiet_NaN(),
                            std::numeric_limits<double>::infinity()}) {
        for (const auto& values : {std::vector<double>{1, 2, 3}, std::vector<double>{}}) {
            bool rejected = false;
            try { (void)percentile(values, fraction); }
            catch (const std::invalid_argument&) { rejected = true; }
            if (!rejected) {
                std::cerr << "FAIL: invalid percentile fraction was not rejected\n";
                return 1;
            }
        }
    }
    if (percentile({3, 1, 2}, .5) != 2 || percentile({3, 1, 2}, 1) != 3 ||
        percentile({3, 1, 2}, std::numeric_limits<double>::denorm_min()) != 1 ||
        percentile({}, .5) != 0 || percentile({7}, 1) != 7) {
        std::cerr << "FAIL: valid nearest-rank percentile changed\n";
        return 1;
    }
    std::cout << "PASS: percentile boundary regressions\n";
}
