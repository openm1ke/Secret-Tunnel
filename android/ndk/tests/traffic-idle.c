/* Standalone Android NDK regression. No VPN, root or network needed. */
#include <assert.h>
#include <stdio.h>
#include <unistd.h>
#include "../st-traffic.c"

static void *wake(void *packet)
{
    for (;;) {
        pthread_mutex_lock(&lock);
        int parked = waiting;
        pthread_mutex_unlock(&lock);
        if (parked)
            break;
        usleep(1000);
    }
    if (packet)
        st_traffic_packet(packet, 32, 0);
    else
        st_traffic_enable(NULL, NULL, JNI_FALSE);
    return NULL;
}

static double now(void)
{
    struct timespec t;
    assert(clock_gettime(CLOCK_MONOTONIC, &t) == 0);
    return t.tv_sec + t.tv_nsec / 1e9;
}

int main(void)
{
    alarm(10);
    uint8_t bytes[32] = {0x45, [9] = 17};
    struct pbuf packet = { .payload = bytes, .len = sizeof(bytes), .tot_len = sizeof(bytes) };
    for (int with_packet = 0; with_packet <= 1; ++with_packet) {
        st_traffic_enable(NULL, NULL, JNI_TRUE);
        for (int i = 0; i < 8; ++i)
            assert(!await_rows());
        pthread_t thread;
        assert(pthread_create(&thread, NULL, wake, with_packet ? &packet : NULL) == 0);
        double start = now();
        assert(await_rows() == with_packet);
        double elapsed = now() - start;
        assert(pthread_join(thread, NULL) == 0);
        printf("%s wake %.3f ms\n", with_packet ? "packet" : "stop", elapsed * 1000);
        assert(elapsed < 0.70);
        if (with_packet) {
            assert(empty_drains == 0);
            uint64_t total = 0;
            for (size_t i = 0; i <= SLOTS; ++i)
                total += rows[i].up;
            assert(total == 32);
        }
    }
    st_traffic_enable(NULL, NULL, JNI_FALSE);
    assert(!await_rows());
    st_traffic_packet(&packet, 32, 0);
    assert(!await_rows());
    st_traffic_enable(NULL, NULL, JNI_TRUE);
    for (int i = 0; i < 8; ++i)
        assert(!await_rows());
    double start = now();
    assert(!await_rows());
    double elapsed = now() - start;
    printf("idle timer %.3f ms\n", elapsed * 1000);
    assert(elapsed >= 3.70 && elapsed < 5.0);
    puts("PASS");
}
