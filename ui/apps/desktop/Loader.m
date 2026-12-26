// CEF requires an NSApplication subclass before the event loop is created.
// Only the signed bundle includes the browser. Snapshots and the web demo use
// the regular Rune application and never load Chromium.
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#include <dlfcn.h>

// Rune derives Command shortcuts from charactersIgnoringModifiers. On a Thai
// layout those can still be Thai even when macOS supplies Latin characters.
// Translate just the editing chords, before Rune routes them to the focused
// field or text selection. Never read the clipboard or change ordinary input.
static NSEvent *editingKey(NSEvent *event) {
    NSEventModifierFlags flags = event.modifierFlags;
    if (!(flags & NSEventModifierFlagCommand) ||
        (flags & (NSEventModifierFlagControl | NSEventModifierFlagOption))) return event;
    NSString *original = event.charactersIgnoringModifiers;
    if (!original.length || [original characterAtIndex:0] < 0x0E00 ||
        [original characterAtIndex:0] > 0x0E7F) return event;
    NSString *key;
    switch (event.keyCode) {
        case kVK_ANSI_A: key = @"a"; break;
        case kVK_ANSI_C: key = @"c"; break;
        case kVK_ANSI_V: key = @"v"; break;
        case kVK_ANSI_X: key = @"x"; break;
        case kVK_ANSI_Z: key = @"z"; break;
        default: return event;
    }
    if (flags & NSEventModifierFlagShift) key = key.uppercaseString;
    return [NSEvent keyEventWithType:event.type location:event.locationInWindow
        modifierFlags:flags timestamp:event.timestamp windowNumber:event.windowNumber
        context:nil characters:key charactersIgnoringModifiers:key
        isARepeat:event.isARepeat keyCode:event.keyCode] ?: event;
}

/// What macOS or the keeper starts to do one small thing. It has no window, so it needs no browser.
static BOOL hasNoWindow(void) {
    NSArray<NSString *> *arguments = NSProcessInfo.processInfo.arguments;
    return arguments.count > 1 && [@[ @"--notify", @"--start-keeper", @"--login" ] containsObject:arguments[1]];
}

__attribute__((constructor)) static void installBrowser(void) {
    @autoreleasepool {
        if (hasNoWindow()) return;
        [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown | NSEventMaskKeyUp
            handler:^NSEvent *(NSEvent *event) { return editingKey(event); }];
        NSString *path = [NSBundle.mainBundle.privateFrameworksPath stringByAppendingPathComponent:@"WajaBrowser.dylib"];
        if (!path || ![NSFileManager.defaultManager fileExistsAtPath:path]) return;
        void *module = dlopen(path.fileSystemRepresentation, RTLD_NOW | RTLD_LOCAL);
        if (!module) NSLog(@"Cannot load browser module: %s", dlerror());
    }
}
