// CEF requires an NSApplication subclass before the event loop is created.
// Only the signed bundle includes the browser. Snapshots and the web demo use
// the regular Rune application and never load Chromium.
#import <AppKit/AppKit.h>
#include <dlfcn.h>

__attribute__((constructor)) static void installBrowser(void) {
    @autoreleasepool {
        NSString *path = [NSBundle.mainBundle.privateFrameworksPath stringByAppendingPathComponent:@"WajaBrowser.dylib"];
        if (!path || ![NSFileManager.defaultManager fileExistsAtPath:path]) return;
        void *module = dlopen(path.fileSystemRepresentation, RTLD_NOW | RTLD_LOCAL);
        if (!module) NSLog(@"Cannot load browser module: %s", dlerror());
    }
}
