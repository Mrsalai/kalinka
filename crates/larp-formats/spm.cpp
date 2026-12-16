#define NOMINMAX
#define NO_DEFAULT_MAPPING
#include <windows.h>
#include <ctime>
#include <cerrno>
#include <algorithm>
constexpr int CLOCK_REALTIME = TIME_UTC;
static int clock_gettime(int, timespec* t) {
    return timespec_get(t, TIME_UTC) ? 0 : -1;
}
// FastFlow's Windows pthread shim lacks the timed condition wait.
static int pthread_cond_timedwait(CONDITION_VARIABLE* cv, CRITICAL_SECTION* cs, const timespec* end) {
    timespec now{};
    timespec_get(&now, TIME_UTC);
    auto ns = (end->tv_sec - now.tv_sec) * 1000000000LL + end->tv_nsec - now.tv_nsec;
    DWORD ms = static_cast<DWORD>(std::clamp((ns + 999999) / 1000000, 0LL, 4294967294LL));
    return SleepConditionVariableCS(cv, cs, ms) ? 0 : (GetLastError() == ERROR_TIMEOUT ? ETIMEDOUT : EINVAL);
}
#include <omp.h>
#include <ff/ff.hpp>
#include <ff/parallel_for.hpp>

using Job = void (*)(void*, int);

static void openmp_bands(int count, Job job, void* context) {
    #pragma omp parallel for schedule(static) num_threads(count)
    for (int i = 0; i < count; ++i) job(context, i);
}

extern "C" void spm_bands(int count, Job job, void* context, int fast) {
    if (!fast) return openmp_bands(count, job, context);
    // Rust holds the process-wide batch lock through the join.
    static ff::ParallelFor pool(8, false, false);
    pool.parallel_for(0, count, 1, 1, [=](long i) { job(context, i); }, count);
}
