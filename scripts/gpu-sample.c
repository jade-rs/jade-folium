// Sample a single Apple GPU without starting an ioreg process each time.
// clang -O2 scripts/gpu-sample.c -framework IOKit -framework CoreFoundation -o /tmp/folium-gpu
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>

static int read_bytes(CFDictionaryRef stats, CFStringRef key, long long *result) {
    CFNumberRef n = CFDictionaryGetValue(stats, key);
    return n && CFGetTypeID(n) == CFNumberGetTypeID() &&
           CFNumberGetValue(n, kCFNumberLongLongType, result);
}

int main(void) {
    io_service_t device = IOServiceGetMatchingService(
        kIOMainPortDefault, IOServiceMatching("IOAccelerator"));
    if (!device) return 1;
    puts("unix,allocated,in_use");
    do {
        long long allocated, used;
        CFTypeRef stats = IORegistryEntryCreateCFProperty(
            device, CFSTR("PerformanceStatistics"), kCFAllocatorDefault, 0);
        if (!stats || CFGetTypeID(stats) != CFDictionaryGetTypeID() ||
            !read_bytes(stats, CFSTR("Alloc system memory"), &allocated) ||
            !read_bytes(stats, CFSTR("In use system memory"), &used)) {
            fputs("Apple GPU statistics unavailable\n", stderr);
            return 1;
        }
        CFRelease(stats);
        printf("%lld,%lld,%lld\n", (long long)time(NULL), allocated, used);
        if (fflush(stdout) != 0) return 1;
        sleep(1);
    } while (1);
}
