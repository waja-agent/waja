// macOS browser module. The Rune slot owns the native pane; Chromium owns
// rendering in sandboxed helper processes. Agent control uses a private, in-process CEF observer.
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import "CefRuntime.h"
#import "include/cef_application_mac.h"
#import "include/capi/cef_client_capi.h"
#include <crt_externs.h>

static BOOL addressShortcut(NSEvent *event);
static BOOL tabClick(NSEvent *event);
static void navigate(void);
static const short navigateEvent = 0x5742;

@interface WajaApplication : NSApplication <CefAppProtocol>
@property(nonatomic,getter=isHandlingSendEvent) BOOL handlingSendEvent;
@end
@implementation WajaApplication
- (void)sendEvent:(NSEvent *)event {
    BOOL previous = self.isHandlingSendEvent;
    self.handlingSendEvent = YES;
    @try {
        if (event.type == NSEventTypeApplicationDefined && event.subtype == navigateEvent) {
            navigate();
            return;
        }
        if ((event.type == NSEventTypeLeftMouseDown || event.type == NSEventTypeLeftMouseUp) && tabClick(event)) return;
        if (event.type == NSEventTypeKeyDown && addressShortcut(event)) return;
        [super sendEvent:event];
    }
    @finally { self.handlingSendEvent = previous; }
}
@end

// A private one-way stream from the desktop shell. No URL on disk, in the
// clipboard, or in a command line. Consume complete frames on the main queue,
// including requests sent before Rune has mounted its native view.
static NSPipe *navigation, *replies;
static void control(NSArray *request);
static void previewLink(NSString *url);
static void popupTab(NSString *target, int owner);
static NSMutableDictionary<NSNumber *,NSString *> *titles;
static void reply(NSArray *packet) {
    static dispatch_queue_t queue;
    if (!queue) queue = dispatch_queue_create("app.waja.browser.reply",DISPATCH_QUEUE_SERIAL);
    NSMutableData *line = [[NSJSONSerialization dataWithJSONObject:packet options:0 error:nil] mutableCopy];
    [line appendBytes:"\n" length:1];
    dispatch_async(queue, ^{ [replies.fileHandleForWriting writeData:line]; });
}
static void chrome(NSString *action) { reply(@[@0,@YES,action]); }

#import "BrowserBookmarks.h"

static NSString *pendingURL;
static NSAppearance *browserAppearance;
static void receiveNavigation(NSData *data) {
    static NSMutableData *buffer;
    if (!buffer) buffer = [NSMutableData data];
    [buffer appendData:data];
    NSData *newline = [@"\n" dataUsingEncoding:NSUTF8StringEncoding];
    while (buffer.length) {
        NSRange end = [buffer rangeOfData:newline options:0 range:NSMakeRange(0,buffer.length)];
        if (end.location == NSNotFound) break;
        NSString *message = [[NSString alloc] initWithBytes:buffer.bytes length:end.location encoding:NSUTF8StringEncoding];
        if ([message isEqual:@"dark"]) browserAppearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
        else if ([message isEqual:@"light"]) browserAppearance = [NSAppearance appearanceNamed:NSAppearanceNameAqua];
        else if ([message isEqual:@"system"]) browserAppearance = nil;
        else if ([message hasPrefix:@"bookmarks "]) {
            NSArray *parts = [message componentsSeparatedByString:@" "];
            if (parts.count == 3) dispatch_async(dispatch_get_main_queue(), ^{
                bookmarkAction(parts[2], [parts[1] isEqual:@"th"]);
            });
        }
        else if ([message hasPrefix:@"hover "]) previewLink([message substringFromIndex:6]);
        else if ([message hasPrefix:@"["]) {
            NSArray *request = [NSJSONSerialization JSONObjectWithData:[message dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
            if (request.count == 2) control(request);
        } else pendingURL = message;
        [buffer replaceBytesInRange:NSMakeRange(0,NSMaxRange(end)) withBytes:NULL length:0];
    }
}

__attribute__((constructor)) static void install(void) {
    [WajaApplication sharedApplication];
    navigation = [NSPipe pipe];
    replies = [NSPipe pipe];
    setenv("WAJA_BROWSER_REPLY_FD", @(replies.fileHandleForReading.fileDescriptor).stringValue.UTF8String, 1);
    NSString *number = @(navigation.fileHandleForWriting.fileDescriptor).stringValue;
    setenv("WAJA_BROWSER_FD", number.UTF8String, 1);
    navigation.fileHandleForReading.readabilityHandler = ^(NSFileHandle *reader) {
        NSData *data = reader.availableData;
        dispatch_async(dispatch_get_main_queue(), ^{ receiveNavigation(data); });
    };
}

static __typeof__(&cef_do_message_loop_work) pump;
static __typeof__(&cef_shutdown) shutdownCEF;
static __typeof__(&cef_browser_host_create_browser_sync) create;
static __typeof__(&cef_string_userfree_utf16_free) freeString;
static NSTimer *timer;
static BOOL started;
static int browsers;

static NSString *readString(const cef_string_t *value) {
    return value && value->length ? [NSString stringWithCharacters:value->str length:value->length] : @"";
}

static cef_string_t borrowed(NSMutableData *storage, NSString *text) {
    storage.length = sizeof(unichar) * text.length;
    [text getCharacters:storage.mutableBytes range:NSMakeRange(0, text.length)];
    return (cef_string_t){.str=storage.mutableBytes, .length=text.length};
}

// The client and handlers are stateless singletons, pinned for process lifetime.
// The CEF callback arguments transfer a reference. Release each exactly once.
static void retainStatic(cef_base_ref_counted_t *base) {}
static int never(cef_base_ref_counted_t *base) { return 0; }
static int always(cef_base_ref_counted_t *base) { return 1; }
#define STATIC_BASE(type) { sizeof(type), retainStatic, never, never, always }
#define DROP(obj) do { if (obj) (obj)->base.release(&(obj)->base); } while (0)

static int beforeBrowse(cef_request_handler_t *self, cef_browser_t *browser,
                        cef_frame_t *frame, cef_request_t *request, int gesture, int redirect) {
    cef_string_userfree_t url = request->get_url(request);
    NSString *value = readString(url);
    BOOL allow = webURL([NSURL URLWithString:value]) ||
                 (!frame->is_main(frame) && [value isEqual:@"about:blank"]);
    if (url) freeString(url);
    DROP(frame);
    DROP(request);
    DROP(browser);
    return !allow;
}

static int beforePopup(cef_life_span_handler_t *self, cef_browser_t *browser, cef_frame_t *frame,
                       int popup, const cef_string_t *target, const cef_string_t *name,
                       cef_window_open_disposition_t disposition, int gesture,
                       const cef_popup_features_t *features, cef_window_info_t *info,
                       cef_client_t **client, cef_browser_settings_t *settings,
                       cef_dictionary_value_t **extra, int *noJS) {
    if (gesture && webURL([NSURL URLWithString:readString(target)])) {
        popupTab(readString(target),browser->get_identifier(browser));
    }
    DROP(frame);
    DROP(browser);
    return 1;
}
static void closed(cef_life_span_handler_t *self, cef_browser_t *browser) {
    [titles removeObjectForKey:@(browser->get_identifier(browser))];
    browsers--;
    DROP(browser);
}
static cef_life_span_handler_t *lifecycle(cef_client_t *client) {
    static cef_life_span_handler_t handler = {
        .base=STATIC_BASE(cef_life_span_handler_t), .on_before_popup=beforePopup, .on_before_close=closed
    };
    return &handler;
}
static cef_request_handler_t *policy(cef_client_t *client) {
    static cef_request_handler_t handler = {
        .base=STATIC_BASE(cef_request_handler_t), .on_before_browse=beforeBrowse
    };
    return &handler;
}
static void titleChanged(cef_display_handler_t *self, cef_browser_t *browser, const cef_string_t *title) {
    if (!titles) titles = [NSMutableDictionary dictionary];
    titles[@(browser->get_identifier(browser))] = readString(title);
    DROP(browser);
}
static cef_display_handler_t *displayHandler(cef_client_t *client) {
    static cef_display_handler_t handler = {
        .base=STATIC_BASE(cef_display_handler_t), .on_title_change=titleChanged
    };
    return &handler;
}
static cef_client_t client = {
    .get_display_handler=displayHandler,
    .base=STATIC_BASE(cef_client_t), .get_life_span_handler=lifecycle, .get_request_handler=policy
};

static BOOL start(void) {
    if (started) {
        timer.fireDate = NSDate.date;
        return YES;
    }
    if (![NSApp conformsToProtocol:@protocol(CefAppProtocol)]) return NO;
    NSString *path = [NSBundle.mainBundle.privateFrameworksPath stringByAppendingPathComponent:@CEF_LIBRARY];
    void *lib = loadCEF(path.fileSystemRepresentation);
    if (!lib) return NO;
    __typeof__(&cef_initialize) initialize = dlsym(lib,"cef_initialize");
    shutdownCEF = dlsym(lib,"cef_shutdown");
    pump = dlsym(lib,"cef_do_message_loop_work");
    create = dlsym(lib,"cef_browser_host_create_browser_sync");
    freeString = dlsym(lib,"cef_string_userfree_utf16_free");
    if (!initialize || !shutdownCEF || !pump || !create || !freeString) return NO;
    cef_main_args_t args = { *_NSGetArgc(), *_NSGetArgv() };
    cef_settings_t settings = { .size=sizeof(settings), .command_line_args_disabled=1,
                                .log_severity=LOGSEVERITY_ERROR };
    NSString *root = [NSHomeDirectory() stringByAppendingPathComponent:@"Library/Caches/app.waja.mac/Chromium"];
    __attribute__((objc_precise_lifetime)) NSMutableData *storage = [NSMutableData data];
    settings.root_cache_path = borrowed(storage, root);
    // Never request the default Chrome/Chromium Safe Storage item.
    __attribute__((objc_precise_lifetime)) NSMutableData *service = [NSMutableData data];
    __attribute__((objc_precise_lifetime)) NSMutableData *account = [NSMutableData data];
    settings.keychain_service_name = borrowed(service, @"Waja Browser Safe Storage");
    settings.keychain_account_name = borrowed(account, @"Waja Browser");
    if (!initialize(&args,&settings,NULL,NULL)) return NO;
    started = YES;
    timer=[NSTimer timerWithTimeInterval:1.0/60 repeats:YES block:^(NSTimer *t){
        pump();
        if (!browsers) t.fireDate = [NSDate dateWithTimeIntervalSinceNow:0.5];
    }];
    [NSRunLoop.mainRunLoop addTimer:timer forMode:NSRunLoopCommonModes];
    return YES;
}

@interface WajaTab : NSObject
@property(nonatomic,strong) NSView *page;
@property(nonatomic,assign) cef_browser_t *browser;
@property(nonatomic,copy) NSString *title;
@property(nonatomic,strong) NSURL *url;
@property(nonatomic,strong) NSButton *button;
@property(nonatomic,strong) NSButton *close;
@property(nonatomic,strong) NSImage *thumbnail;
@property(nonatomic,assign) NSUInteger attempts;
@end
@implementation WajaTab
@end

@interface WajaBrowser : NSView
- (void)newTab:(id)sender;
- (void)closeTab:(id)sender;
- (void)openTarget:(NSString *)target;
- (void)findText:(id)sender;
- (void)visit:(id)sender;
- (cef_browser_t *)visibleBrowser;
@property(nonatomic, readonly) NSTextField *address;
@property(nonatomic, readonly) NSMutableArray<WajaTab *> *tabs;
@end
static NSHashTable<WajaBrowser *> *panes;
#import "BrowserControl.h"
#import "BrowserPreview.h"
static void popupTab(NSString *target, int owner) {
    dispatch_async(dispatch_get_main_queue(), ^{
        for (WajaBrowser *pane in panes) {
            cef_browser_t *browser = pane.visibleBrowser;
            if (browser && browser->get_identifier(browser) == owner) {
                [pane openTarget:target];
                break;
            }
        }
    });
}
static __weak WajaBrowser *ready;
static void navigate(void) {
    WajaBrowser *pane = ready;
    ready = nil;
    NSString *target = pendingURL;
    pendingURL = nil;
    if (!pane.window || pane.isHiddenOrHasHiddenAncestor || !target) return;
    [pane openTarget:target];
}
// Rune has no AppKit Edit menu. Match the active field editor, which
// can be hosted outside the native slot. Leave all other shortcuts alone.
static BOOL addressShortcut(NSEvent *event) {
    if (!(event.modifierFlags & NSEventModifierFlagCommand) ||
        (event.modifierFlags & (NSEventModifierFlagShift | NSEventModifierFlagControl | NSEventModifierFlagOption))) return NO;
    NSWindow *window = event.window ?: NSApp.keyWindow;
    for (WajaBrowser *pane in panes) {
        NSText *editor = pane.address.currentEditor;
        if (pane.window != window || pane.isHiddenOrHasHiddenAncestor) continue;
        NSPoint point = [pane convertPoint:window.mouseLocationOutsideOfEventStream fromView:nil];
        if (editor || NSPointInRect(point,pane.bounds) ||
            ([window.firstResponder isKindOfClass:NSView.class] && [(NSView *)window.firstResponder isDescendantOf:pane])) {
            switch (event.keyCode) {
                case kVK_ANSI_T: [pane newTab:nil]; return YES;
                case kVK_ANSI_W: [pane closeTab:nil]; return YES;
                case kVK_ANSI_L: [pane.address selectText:nil]; return YES;
                case kVK_ANSI_F: if (pane.visibleBrowser) { [pane findText:nil]; return YES; }
            }
        }
        if (!editor) continue;
        // Match the physical editing keys even on Thai keyboard layouts.
        switch (event.keyCode) {
            case kVK_ANSI_A: [editor selectAll:pane]; return YES;
            case kVK_ANSI_C: [editor copy:pane]; return YES;
            case kVK_ANSI_X: [editor cut:pane]; return YES;
            case kVK_ANSI_V: [editor paste:pane]; return YES;
        }
    }
    return NO;
}

// Rune and AppKit both handle tracking in the full-size content window.
// Only complete a native button press when it ends on the original button.
// Leave web content, text fields, dragging and resize gestures to the host.
static BOOL tabClick(NSEvent *event) {
    static __weak NSButton *pressed;
    if (event.type == NSEventTypeLeftMouseUp) {
        NSButton *button = pressed;
        if (!button) return NO;
        pressed = nil;
        [button highlight:NO];
        NSPoint end = [button convertPoint:event.locationInWindow fromView:nil];
        if (button.window == event.window && !button.isHiddenOrHasHiddenAncestor &&
            button.enabled && NSPointInRect(end,button.visibleRect)) {
            [NSApp sendAction:button.action to:button.target from:button];
        }
        return YES;
    }
    [pressed highlight:NO];
    pressed = nil;
    for (WajaBrowser *pane in panes) {
        if (pane.window != event.window || pane.isHiddenOrHasHiddenAncestor) continue;
        NSView *hit = [pane hitTest:[pane.superview convertPoint:event.locationInWindow fromView:nil]];
        if ([hit isKindOfClass:NSButton.class] && [(NSButton *)hit target] == pane && [(NSButton *)hit isEnabled]) {
            pressed = (NSButton *)hit;
            [pressed highlight:YES];
            return YES;
        }
    }
    return NO;
}

@implementation WajaBrowser {
    BOOL _thai;
    NSMutableArray<WajaTab *> *_tabs;
    WajaTab *_active;
    NSScrollView *_strip;
    NSButton *_add, *_expand, *_fold, *_files, *_more, *_ask, *_paste;
    NSBox *_line, *_rule;
    NSView *_home, *_pill;
    NSImageView *_searchIcon;
    NSTextField *_openLabel, *_suggested;
    NSArray<NSButton *> *_tiles;
    NSMutableArray<NSView *> *_tileIcons, *_tileNames;
    NSMutableArray<NSURL *> *_history;
    NSMutableArray<NSButton *> *_recent;
    CGFloat _deviceWidth;
    BOOL _revealTab;
    NSView *_page;
    NSTextField *_notice;
    NSButton *_back, *_forward, *_reload, *_external;
    cef_browser_t *_browser;
    NSURL *_url;
    NSTimer *_refresh;
}

- (NSButton *)button:(NSString *)symbol label:(NSString *)label action:(SEL)action {
    NSImage *image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:label];
    NSButton *button = [NSButton buttonWithImage:image target:self action:action];
    button.bordered = NO;
    button.toolTip = label;
    button.accessibilityLabel = label;

    return button;
}

- (instancetype)initWithFrame:(NSRect)rect {
    if (!(self = [super initWithFrame:rect])) return nil;
    NSString *path = [NSHomeDirectory() stringByAppendingPathComponent:@"Library/Application Support/Waja/settings.json"];
    NSData *data = [NSData dataWithContentsOfFile:path];
    id settings = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL] : nil;
    _thai = [settings isKindOfClass:NSDictionary.class] && [@"th" isEqual:settings[@"language"]];
    self.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    self.appearance = browserAppearance;
    _address = [NSTextField textFieldWithString:@""];
    _address.placeholderString = (_thai ? @"https:// หรือ http://localhost" : @"https:// or http://localhost");
    _address.accessibilityLabel = (_thai ? @"ที่อยู่เว็บ" : @"Web address");
    _address.bezelStyle = NSTextFieldRoundedBezel;
    _address.usesSingleLineMode = YES;
    _address.lineBreakMode = NSLineBreakByTruncatingTail;
    _address.target = self;
    _address.action = @selector(visit:);
    _address.cell.sendsActionOnEndEditing = NO;
    [_address setContentCompressionResistancePriority:NSLayoutPriorityDefaultLow forOrientation:NSLayoutConstraintOrientationHorizontal];
    _back = [self button:@"chevron.left" label:(_thai ? @"ย้อนกลับ" : @"Back") action:@selector(back:)];
    _forward = [self button:@"chevron.right" label:(_thai ? @"ไปข้างหน้า" : @"Forward") action:@selector(forward:)];
    _reload = [self button:@"arrow.clockwise" label:(_thai ? @"โหลดใหม่" : @"Reload") action:@selector(reload:)];
    _external = [self button:@"arrow.up.right.square" label:(_thai ? @"เปิดในเบราว์เซอร์ของเครื่อง" : @"Open in default browser") action:@selector(external:)];
    [self setupChrome];
    _back.enabled = _forward.enabled = _reload.enabled = _external.enabled = NO;
    if (!panes) panes = [NSHashTable weakObjectsHashTable];
    [panes addObject:self];
    return self;
}

#import "BrowserChrome.h"

- (cef_browser_t *)visibleBrowser {
    return self.window.isVisible && !self.isHiddenOrHasHiddenAncestor && !_page.hidden &&
        _browser && _browser->is_valid(_browser) ? _browser : NULL;
}
- (void)updateBar {
    if (!_browser || !_browser->is_valid(_browser)) return;
    if (!_page.hidden && !_browser->is_loading(_browser)) _notice.hidden = YES;
    _back.enabled = _browser->can_go_back(_browser);
    _forward.enabled = _browser->can_go_forward(_browser);
    cef_frame_t *frame = _browser->get_main_frame(_browser);
    if (!frame) return;
    cef_string_userfree_t value = frame->get_url(frame);
    NSURL *url = [NSURL URLWithString:readString(value)];
    if (value) freeString(value);
    DROP(frame);
    if (webURL(url) && ![url isEqual:_url]) {
        if (!_page.hidden) _notice.hidden = YES;
        _url = _active.url = url;
        _active.thumbnail = nil;
        _active.attempts = 0;
        [_history removeObject:url];
        [_history insertObject:url atIndex:0];
        if (_history.count > 30) [_history removeLastObject];
        if (!_address.currentEditor) _address.stringValue = url.absoluteString;
        _external.enabled = _reload.enabled = YES;
    }
    NSString *title = titles[@(_browser->get_identifier(_browser))];
    title = title.length ? title : _url.host;
    if (title && ![_active.title isEqual:title]) {
        _active.title = title;
        [self setTabCaption:_active];
        _active.button.toolTip = _url.absoluteString;
    }
    if (_url && !_active.thumbnail && _active.attempts < 2 && !_browser->is_loading(_browser) && self.visibleBrowser)
        captureTab(self,_active,NO);
}
- (void)back:(id)sender { if (_browser) _browser->go_back(_browser); }
- (void)forward:(id)sender { if (_browser) _browser->go_forward(_browser); }
- (void)reload:(id)sender {
    _active.thumbnail = nil;
    _active.attempts = 0;
    if (_browser) _browser->reload(_browser);
}
- (void)external:(id)sender {
    if (webURL(_url)) [NSWorkspace.sharedWorkspace openURL:_url];
}
- (void)pasteAddress:(id)sender {
    [_address selectText:self];
    [_address.currentEditor paste:self];
}
- (void)visit:(id)sender {
    NSString *value = [_address.stringValue stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    NSURL *url = [self destination:value];
    if (!webURL(url) || value.length > 2000 || [value containsString:@"\\"]) {
        _notice.stringValue = (_thai ? @"กรอกที่อยู่แบบ https:// หรือ http:// ให้ครบ" : @"Enter a full https:// or http:// address");
        _notice.hidden = NO;
        if (_browser) { NSBeep(); _address.stringValue = _url.absoluteString ?: @""; _notice.hidden = YES; }
        return;
    }
    if (_address.currentEditor) [self.window makeFirstResponder:nil];
    _page.hidden = NO;
    self.needsLayout = YES;
    _notice.hidden = _browser != NULL;
    _notice.stringValue = (_thai ? @"กำลังเปิด Chromium…" : @"Opening Chromium…");
    __attribute__((objc_precise_lifetime)) NSMutableData *storage = [NSMutableData data];
    cef_string_t address = borrowed(storage,url.absoluteString);
    if (_browser) {
        if (!_browser->is_valid(_browser)) return;
        cef_frame_t *frame = _browser->get_main_frame(_browser);
        if (frame) frame->load_url(frame,&address);
        DROP(frame);
        return;
    }
    if (start()) {
        [self layoutSubtreeIfNeeded];
        cef_window_info_t window = { .size=sizeof(window), .parent_view=(__bridge void *)_page,
            .bounds={0,0,(int)_page.bounds.size.width,(int)_page.bounds.size.height},
            .runtime_style=CEF_RUNTIME_STYLE_ALLOY };
        cef_browser_settings_t settings = { .size=sizeof(settings) };
        _browser = create(&window,&client,&address,&settings,NULL,NULL);
    }
    if (!_browser) {
        self.needsLayout = YES;
        _notice.stringValue = (_thai ? @"เปิด Chromium ไม่สำเร็จ" : @"Could not open Chromium");
        _notice.hidden = NO;
        _page.hidden = YES;
        return;
    }
    _active.browser = _browser;
    self.needsLayout = YES;
    browsers++;
    for (NSView *child in _page.subviews) {
        child.frame = _page.bounds;
        child.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    }
    if (_refresh) return;
    __weak WajaBrowser *weak = self;
    _refresh=[NSTimer scheduledTimerWithTimeInterval:0.2 repeats:YES block:^(NSTimer *t) {
        [weak updateBar];
    }];
}
- (void)stop {
    [_refresh invalidate];
    if (self == controlledPane) detachControl();
    for (WajaTab *tab in _tabs) [self releaseTab:tab];
    _browser=NULL;
}
- (void)dealloc { [self stop]; }
+ (void)quit:(NSNotification *)note {
    if (!started) return;
    clearSnapshot();
    for (WajaBrowser *pane in panes.allObjects) [pane stop];
    [timer invalidate];
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:2];
    while (browsers && deadline.timeIntervalSinceNow > 0) {
        pump();
        [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
    }
    if (!browsers) shutdownCEF();
    started=NO;
}
// The pinned Rune shell mounts a flipped RuneNativeViewContainer in a clipping
// view. Observe AppKit layout, avoiding a raw pointer across the Rust ABI.
+ (void)mount:(NSView *)view {
    if ([view isKindOfClass:WajaBrowser.class]) return;
    if ([view.className isEqual:@"RuneNativeViewContainer"]) {
        if (!view.subviews.count) [view addSubview:[[self alloc] initWithFrame:view.bounds]];
        WajaBrowser *pane = (WajaBrowser *)view.subviews.firstObject;
        if (![pane isKindOfClass:self]) return;
        if (pane.appearance != browserAppearance) pane.appearance = browserAppearance;
        if (!ready && pendingURL && !pane.isHiddenOrHasHiddenAncestor &&
            pane.bounds.size.width > 0 && pane.bounds.size.height > 0) {
            // Initialize Chromium from normal event dispatch, outside the run-loop
            // observer that discovers the slot. CEF installs its own observers.
            ready = pane;
            [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint
                modifierFlags:0 timestamp:0 windowNumber:view.window.windowNumber context:nil
                subtype:navigateEvent data1:0 data2:0] atStart:NO];
        }
        return;
    }
    for (NSView *child in view.subviews) [self mount:child];
}
+ (void)load {
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(quit:) name:NSApplicationWillTerminateNotification object:nil];
    // Rune may create its native container after NSWindowDidUpdate, with
    // no subsequent update until the next click. Inspect the finished layout
    // as the main loop goes idle, without a polling timer.
    CFRunLoopObserverRef observer = CFRunLoopObserverCreateWithHandler(NULL,
        kCFRunLoopBeforeWaiting, true, 0, ^(CFRunLoopObserverRef o, CFRunLoopActivity a) {
            if (!NSClassFromString(@"RuneNativeViewContainer")) return;
            for (NSWindow *window in NSApp.windows) {
                if (window.isVisible) [self mount:window.contentView];
            }
        });
    CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
    CFRelease(observer);
}
@end
