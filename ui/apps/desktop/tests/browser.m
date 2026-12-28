// Open an off-screen AppKit host using the browser module shipped with Waja.
// The shell script supplies two loopback pages and an isolated cache.
// Build the loader in this test translation unit so we can exercise the
// event translation without delivering keystrokes to the user's clipboard.
#import "../Loader.m"
#import <Security/Security.h>
@interface RuneNativeViewContainer : NSView
@end
@implementation RuneNativeViewContainer
@end

static void clickTabButton(NSButton *button) {
    NSPoint center = [button convertPoint:NSMakePoint(NSMidX(button.bounds),NSMidY(button.bounds)) toView:nil];
    for (NSNumber *type in @[@(NSEventTypeLeftMouseDown),@(NSEventTypeLeftMouseUp)]) {
        NSEvent *event = [NSEvent mouseEventWithType:type.unsignedIntegerValue location:center modifierFlags:0 timestamp:0
            windowNumber:button.window.windowNumber context:nil eventNumber:0 clickCount:1 pressure:1];
        [NSApp sendEvent:event];
    }
}
static BOOL checkShortcuts(NSWindow *window) {
    __block BOOL passed = YES;
    NSEventModifierFlags cmd = NSEventModifierFlagCommand;
    void (^check)(unsigned short, NSEventModifierFlags, NSString *, NSString *) =
        ^(unsigned short code, NSEventModifierFlags flags, NSString *raw, NSString *expected) {
        for (NSNumber *type in @[@(NSEventTypeKeyDown), @(NSEventTypeKeyUp)]) {
            NSEvent *event = [NSEvent keyEventWithType:type.unsignedIntegerValue location:NSZeroPoint
                modifierFlags:flags timestamp:0 windowNumber:window.windowNumber
                context:nil characters:raw charactersIgnoringModifiers:raw isARepeat:NO keyCode:code];
            NSEvent *received = editingKey(event);
            if (![received.charactersIgnoringModifiers isEqual:expected] ||
                received.modifierFlags != flags || received.keyCode != code || received.type != event.type) {
                NSLog(@"FAIL %@ expected %@, got %@", type, expected, received);
                passed = NO;
            }
        }
    };
    check(kVK_ANSI_C, cmd, @"แ", @"c");
    check(kVK_ANSI_V, cmd, @"อ", @"v");
    check(kVK_ANSI_A, cmd, @"ฟ", @"a");
    check(kVK_ANSI_X, cmd, @"ป", @"x");
    check(kVK_ANSI_Z, cmd, @"ผ", @"z");
    check(kVK_ANSI_Z, cmd | NSEventModifierFlagShift, @"ผ", @"Z");
    check(kVK_ANSI_C, 0, @"แ", @"แ");
    check(kVK_ANSI_V, cmd | NSEventModifierFlagOption, @"อ", @"อ");
    check(kVK_ANSI_V, cmd, @"v", @"v");
    if (passed) NSLog(@"PASS Thai and Latin keyboard shortcuts");
    return passed;
}

static void until(BOOL (^condition)(void), NSString *step) {
    NSDate *limit = [NSDate dateWithTimeIntervalSinceNow:45];
    while (!condition() && limit.timeIntervalSinceNow > 0) {
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
        NSEvent *event;
        while ((event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:nil
                                               inMode:NSDefaultRunLoopMode dequeue:YES])) {
            [NSApp sendEvent:event];
        }
        [NSApp updateWindows];
    }
    NSCAssert(condition(), @"Failed at %@", step);
    NSLog(@"PASS %@", step);
}

static NSArray *action(NSFileHandle *writer, NSFileHandle *reader, NSString *action, int target, NSString *text) {
    static int count;
    NSNumber *ticket = @(++count);
    NSDictionary *body = @{@"browser":@{@"action":action,@"target":@(target),@"text":text}};
    NSMutableData *line = [[NSJSONSerialization dataWithJSONObject:@[ticket,body] options:0 error:nil] mutableCopy];
    [line appendBytes:"\n" length:1];
    __block NSArray *response;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0), ^{
        NSMutableData *data = [NSMutableData data];
        while (true) {
            NSData *part = [reader availableData];
            if (!part.length) return;
            [data appendData:part];
            if (((const char *)part.bytes)[part.length-1] == '\n') break;
        }
        dispatch_async(dispatch_get_main_queue(), ^{
            response = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
        });
    });
    [writer writeData:line];
    until(^BOOL {return response != nil;}, action);
    NSCAssert([response[0] isEqual:ticket],@"Unexpected reply");
    return response;
}

/// What Rune does as the browser leaves the screen and comes back: the pane is another one each time.
static void comesBack(NSWindow *window, NSString *home, NSFileHandle *writer, NSFileHandle *reader) {
    __weak NSView *before;
    for (int time = 0; time < 2; time++) {
        @autoreleasepool {
            NSView *box = [[RuneNativeViewContainer alloc] initWithFrame:window.contentView.bounds];
            [window.contentView addSubview:box];
            until(^BOOL { return box.subviews.count == 1; }, @"mount");
            before = box.subviews.firstObject;
            [writer writeData:[[home stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding]];
            NSArray *opened = action(writer,reader,@"open",0,home);
            NSCAssert([opened[1] boolValue] && [opened[2] containsString:@"Waja browser test"],@"%@",opened);
            [box removeFromSuperview];
        }
        until(^BOOL { return !before; }, @"pane is gone");
    }
}

int main(int argc, char **argv) {
    @autoreleasepool {
        NSCAssert(argc == 2, @"Expected a loopback URL");
        NSString *home = [NSString stringWithUTF8String:argv[1]];
        // This test has a temporary home and no login keychain. Fail any
        // prompt in this process instead of asking the desktop user.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        NSCAssert(SecKeychainSetUserInteractionAllowed(false) == errSecSuccess, @"Noninteractive test");
#pragma clang diagnostic pop
        [NSApplication sharedApplication];
        [NSApp finishLaunching];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,500,400)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        window.alphaValue = 0;
        [window orderFront:nil];
        if (!checkShortcuts(window)) return 1;
        NSString *path = [NSString stringWithFormat:@"/dev/fd/%s",getenv("WAJA_BROWSER_FD")];
        NSFileHandle *writer = [NSFileHandle fileHandleForWritingAtPath:path];
        NSCAssert(writer, @"Desktop navigation channel");
        NSString *fd = [NSString stringWithFormat:@"/dev/fd/%s",getenv("WAJA_BROWSER_REPLY_FD")];
        NSFileHandle *reader = [NSFileHandle fileHandleForReadingAtPath:fd];
        NSCAssert(reader,@"Missing private response channel");
        comesBack(window,home,writer,reader);
        NSView *box = [[RuneNativeViewContainer alloc] initWithFrame:window.contentView.bounds];
        [window.contentView addSubview:box];
        until(^BOOL { return box.subviews.count == 1; }, @"mount");
        NSView *pane = box.subviews.firstObject;
        NSView *page = [pane valueForKey:@"page"];
        NSTextField *address = [pane valueForKey:@"address"];
        address.stringValue = home;
        [window makeFirstResponder:address];
        NSText *editor = address.currentEditor;
        NSCAssert(editor, @"Missing URL field editor");
        editor.selectedRange = NSMakeRange(0,0);
        NSEvent *selectAll = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint
            modifierFlags:NSEventModifierFlagCommand timestamp:0 windowNumber:window.windowNumber
            context:nil characters:@"a" charactersIgnoringModifiers:@"a" isARepeat:NO keyCode:0];
        [NSApp sendEvent:selectAll];
        NSCAssert(editor.selectedRange.length == home.length, @"Select URL");
        [window makeFirstResponder:nil];
        NSLog(@"PASS address shortcut");
        void (^visit)(NSString *) = ^(NSString *url) {
            address.stringValue = url;
            [NSApp sendAction:address.action to:address.target from:address];
        };
        for (NSString *bad in @[@"file:///tmp/test", @"javascript:alert(1)", @"https://example.com@localhost/"]) {
            visit(bad);
            NSCAssert(page.hidden && !page.subviews.count, @"Unsafe URL");
        }
        [writer writeData:[[NSString stringWithFormat:@"dark\n%@\n",home] dataUsingEncoding:NSUTF8StringEncoding]];
        until(^BOOL { return !page.hidden && [[pane valueForKey:@"external"] isEnabled]; }, @"load from chat");
        NSCAssert([pane.appearance.name isEqual:NSAppearanceNameDarkAqua], @"Dark browser toolbar");
        [writer writeData:[@"light\n" dataUsingEncoding:NSUTF8StringEncoding]];
        until(^BOOL { return [pane.appearance.name isEqual:NSAppearanceNameAqua]; }, @"light browser toolbar");
        NSArray *read = action(writer,reader,@"read",0,@"");
        NSCAssert([read[2] containsString:@"Waja browser test"] && ![read[2] containsString:@"masked"],@"%@",read);
        NSArray *typed = action(writer,reader,@"type",1,@"ทดสอบ");
        NSCAssert([typed[1] boolValue],@"%@",typed);
        NSArray *selected = action(writer,reader,@"select",2,@"Two");
        NSCAssert([selected[1] boolValue],@"%@",selected);
        NSArray *mismatch = action(writer,reader,@"click",3,@"Wrong label");
        NSCAssert(![mismatch[1] boolValue],@"Mismatched label accepted");
        NSArray *clicked = action(writer,reader,@"click",3,@"Show");
        NSCAssert([clicked[2] containsString:@"ทดสอบTwo"],@"%@",clicked);
        NSArray *translated = action(writer,reader,@"click",4,@"ค้นหา");
        NSCAssert(![translated[1] boolValue] && [translated[2] containsString:@"empty text"],@"%@",translated);
        NSArray *byID = action(writer,reader,@"click",4,@"");
        NSCAssert([byID[1] boolValue] && [byID[2] containsString:@"Results"],@"%@",byID);
        NSArray *scrolled = action(writer,reader,@"scroll",0,@"1500");
        NSCAssert([scrolled[2] containsString:@"Reached bottom"],@"%@",scrolled);
        NSArray *stale = action(writer,reader,@"click",1,@"");
        NSCAssert(![stale[1] boolValue],@"Stale target accepted");
        box.frame = NSMakeRect(0,0,360,310);
        [pane layoutSubtreeIfNeeded];
        NSCAssert(pane.bounds.size.width == 360 && page.bounds.size.width == 360, @"Browser follows divider");
        box.frame = window.contentView.bounds;
        [pane layoutSubtreeIfNeeded];
        NSCAssert(pane.bounds.size.width == 500 && page.bounds.size.width == 500, @"Browser restores width");
        visit([home stringByAppendingString:@"two.html"]);
        until(^BOOL { return [[pane valueForKey:@"back"] isEnabled]; }, @"second page");
        [[pane valueForKey:@"back"] performClick:nil];
        until(^BOOL { return [[pane valueForKey:@"forward"] isEnabled] && [address.stringValue isEqual:home]; }, @"back");
        [[pane valueForKey:@"forward"] performClick:nil];
        until(^BOOL { return [address.stringValue hasSuffix:@"two.html"]; }, @"forward");
        [[pane valueForKey:@"reload"] performClick:nil];
        [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1.0]];
        NSArray *tabs = [pane valueForKey:@"tabs"];
        id first = tabs.firstObject;
        until(^BOOL {return [first valueForKey:@"thumbnail"] != nil;}, @"page thumbnail");
        clickTabButton([pane valueForKey:@"add"]);
        NSCAssert(tabs.count==2 && page.hidden && ![[pane valueForKey:@"home"] isHidden], @"New tab");
        NSString *bare = [home substringFromIndex:7];
        visit(bare);
        until(^BOOL { return [address.stringValue isEqual:home] && ![[pane valueForKey:@"page"] isHidden]; }, @"bare localhost");
        NSCAssert([pane valueForKey:@"page"]!=page,@"Distinct tab surfaces");
        NSArray *fresh = action(writer,reader,@"read",0,@"");
        NSCAssert([fresh[2] containsString:@"Waja browser test"],@"New tab control");
        clickTabButton([first valueForKey:@"button"]);
        NSCAssert([pane valueForKey:@"page"]==page && !page.hidden && [address.stringValue hasSuffix:@"two.html"],@"Restore first tab");
        clickTabButton([first valueForKey:@"close"]);
        NSCAssert(tabs.count==1 && [address.stringValue isEqual:home],@"Close one");
        clickTabButton([tabs.firstObject valueForKey:@"close"]);
        NSCAssert(tabs.count==1 && !address.stringValue.length && ![[pane valueForKey:@"home"] isHidden],@"Last tab resets");
        NSLog(@"PASS new tab, switch, close, reset");
        [NSNotificationCenter.defaultCenter postNotificationName:NSApplicationWillTerminateNotification object:NSApp];
        return 0;
    }
}
