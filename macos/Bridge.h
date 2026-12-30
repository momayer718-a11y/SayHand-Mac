#pragma once
#include <stdint.h>
#include <stdbool.h>
// Synchronous calls. All data belongs to the caller, valid only until return.
bool sh_authorized(uint64_t generation);
void sh_command(const char *action, const char *value);
bool sh_event(int32_t kind, int32_t code, int32_t value, int32_t mods, int32_t x, int32_t y, int32_t dx, int32_t dy);
void sh_frame(uint64_t token, const uint8_t *pixels, int32_t w, int32_t h, int32_t stride);
void sh_screen_error(uint64_t token, const char *message);
// Native diagnostic only. It can observe and address this process exclusively.
#include <CoreGraphics/CoreGraphics.h>
#include <unistd.h>
static inline CFMachPortRef _Nullable SHCreateSelfTap(CGEventTapCallBack _Nonnull fn) CF_RETURNS_RETAINED {
    return CGEventTapCreateForPid(getpid(),kCGHeadInsertEventTap,kCGEventTapOptionDefault,
        CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp) |
        CGEventMaskBit(kCGEventLeftMouseDown) | CGEventMaskBit(kCGEventLeftMouseUp) |
        CGEventMaskBit(kCGEventRightMouseDown) | CGEventMaskBit(kCGEventRightMouseUp) |
        CGEventMaskBit(kCGEventLeftMouseDragged) | CGEventMaskBit(kCGEventScrollWheel),fn,NULL);
}
static inline void SHPostSelf(CGEventRef _Nonnull event) {CGEventPostToPid(getpid(),event);}
#define SH_BRIDGE_ABI 1
uint64_t sh_grid_begin(int32_t x,int32_t y,int32_t width,int32_t height);
int32_t sh_grid_hits(uint64_t token, bool second);
void sh_grid_end(uint64_t token);
uint64_t sh_practice_begin(bool english, bool fast);
void sh_practice_cancel(void);
