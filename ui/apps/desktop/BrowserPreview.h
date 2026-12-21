// Website previews are drawn from open tabs only. Never request a link on hover.
static int snapshotID;
static cef_registration_t *snapshotRegistration;
static __weak WajaTab *snapshotTab;
static NSURL *snapshotURL;
static BOOL saveSnapshot;
static void clearSnapshot(void) {
    DROP(snapshotRegistration);
    snapshotRegistration = NULL;
    snapshotTab = nil;
    snapshotURL = nil;
}
static void snapshotResult(cef_dev_tools_message_observer_t *self, cef_browser_t *browser,
                           int number, int success, const void *bytes, size_t length) {
    DROP(browser);
    if (number != snapshotID || !snapshotRegistration) return;
    NSData *data = success && length < 16*1024*1024 ? [NSData dataWithBytes:bytes length:length] : nil;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (number != snapshotID || !snapshotRegistration) return;
        WajaTab *tab = snapshotTab;
        BOOL valid = [snapshotURL isEqual:tab.url] && tab.browser && tab.browser->is_valid(tab.browser);
        clearSnapshot();
        if (!valid || !data) return;
        NSString *encoded = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil][@"data"];
        if (!encoded) return;
        NSData *jpeg = [[NSData alloc] initWithBase64EncodedString:encoded options:0];
        NSImage *image = [[NSImage alloc] initWithData:jpeg];
        if (!image) return;
        if (saveSnapshot) {
            NSSavePanel *save = [NSSavePanel savePanel];
            save.nameFieldStringValue = @"Waja.jpg";
            [save beginWithCompletionHandler:^(NSModalResponse result) {
                if (result == NSModalResponseOK && ![jpeg writeToURL:save.URL atomically:YES]) NSBeep();
            }];
        } else {
            tab.thumbnail = image;
        }
    });
}
static void captureTab(WajaBrowser *pane, WajaTab *tab, BOOL save) {
    if (!pane.visibleBrowser || !tab.url || (!save && snapshotRegistration)) return;
    clearSnapshot();
    static cef_dev_tools_message_observer_t observer = {
        .base=STATIC_BASE(cef_dev_tools_message_observer_t), .on_dev_tools_method_result=snapshotResult
    };
    cef_browser_host_t *host = tab.browser->get_host(tab.browser);
    if (!host) return;
    snapshotRegistration = host->add_dev_tools_message_observer(host,&observer);
    if (!save) tab.attempts++;
    saveSnapshot = save;
    snapshotTab = tab;
    snapshotURL = tab.url;
    // Keep UI snapshot IDs separate from agent actions.
    int number = snapshotID = MAX(10000000,snapshotID+1);
    NSMutableDictionary *params = [@{@"format":@"jpeg",@"quality":save ? @94 : @70} mutableCopy];
    if (!save) {
        NSSize size = tab.page.bounds.size;
        params[@"clip"] = @{@"x":@0,@"y":@0,@"width":@(size.width),@"height":@(MIN(size.height,size.width*.58)),
                            @"scale":@(MIN(1,380/MAX(1,size.width)))};
    }
    NSData *message = [NSJSONSerialization dataWithJSONObject:@{@"id":@(number),@"method":@"Page.captureScreenshot",
                                                                @"params":params} options:0 error:nil];
    if (!snapshotRegistration || !host->send_dev_tools_message(host,message.bytes,message.length)) clearSnapshot();
    DROP(host);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,3*NSEC_PER_SEC),dispatch_get_main_queue(),^{
        if (number == snapshotID) clearSnapshot();
    });
}

@interface WajaLinkCard : NSPanel
@property(nonatomic,copy) NSString *targetURL;
@end
@implementation WajaLinkCard
- (void)openPage:(id)sender {
    [self orderOut:nil];
    chrome([@"open " stringByAppendingString:self.targetURL]);
}
@end

static WajaLinkCard *card;
static NSUInteger hoverGeneration;
static void previewLink(NSString *value) {
    NSUInteger generation = ++hoverGeneration;
    NSURL *url = [NSURL URLWithString:value];
    if (!webURL(url)) {
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW,230*NSEC_PER_MSEC),dispatch_get_main_queue(),^{
            if (generation != hoverGeneration || !card.visible) return;
            if (NSPointInRect(NSEvent.mouseLocation,card.frame)) previewLink(@"");
            else [card orderOut:nil];
        });
        return;
    }
    [card orderOut:nil];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,250*NSEC_PER_MSEC),dispatch_get_main_queue(),^{
        if (generation != hoverGeneration || !NSApp.active) return;
        WajaTab *match = nil;
        for (WajaBrowser *pane in panes) {
            if (pane.window != NSApp.keyWindow) continue;
            for (WajaTab *tab in pane.tabs) {
                if ([tab.url isEqual:url]) { match = tab; break; }
            }
        }
        NSPoint p = NSEvent.mouseLocation;
        NSRect area = NSApp.keyWindow.screen.visibleFrame;
        CGFloat h = match.thumbnail ? 268 : 84;
        CGFloat x = MAX(NSMinX(area),MIN(p.x-14,NSMaxX(area)-340));
        CGFloat y = p.y-h-6 < NSMinY(area) ? p.y+10 : p.y-h-6;
        if (!card) {
            card = [[WajaLinkCard alloc] initWithContentRect:NSZeroRect
                styleMask:NSWindowStyleMaskBorderless|NSWindowStyleMaskNonactivatingPanel
                backing:NSBackingStoreBuffered defer:NO];
            card.opaque = NO;
            card.backgroundColor = NSColor.clearColor;
            card.hasShadow = YES;
            card.hidesOnDeactivate = YES;
            card.level = NSFloatingWindowLevel;
        }
        [card setFrame:NSMakeRect(x,y,340,h) display:NO];
        card.targetURL = value;
        card.appearance = browserAppearance;
        NSView *body = [[NSView alloc] initWithFrame:NSMakeRect(0,0,340,h)];
        card.contentView = body;
        body.wantsLayer = YES;
        body.layer.cornerRadius = 12;
        body.layer.masksToBounds = YES;
        [card.effectiveAppearance performAsCurrentDrawingAppearance:^{
            body.layer.backgroundColor = NSColor.controlBackgroundColor.CGColor;
            body.layer.borderWidth = 1;
            body.layer.borderColor = NSColor.separatorColor.CGColor;
        }];
        NSString *origin = url.port ? [NSString stringWithFormat:@"%@:%@",url.host,url.port] : url.host;
        NSTextField *label = [NSTextField labelWithString:origin];
        label.frame = NSMakeRect(14,h-30,228,18);
        label.textColor = NSColor.secondaryLabelColor;
        label.lineBreakMode = NSLineBreakByTruncatingHead;
        label.toolTip = value;
        [body addSubview:label];
        NSButton *open = [NSButton buttonWithTitle:@"Open  ↗" target:card action:@selector(openPage:)];
        open.bordered = NO;
        open.frame = NSMakeRect(251,h-34,80,26);
        [body addSubview:open];
        if (match.thumbnail) {
            NSImageView *image = [NSImageView imageViewWithImage:match.thumbnail];
            image.frame = NSMakeRect(0,42,340,h-84);
            image.imageScaling = NSImageScaleProportionallyUpOrDown;
            [body addSubview:image];
        }
        NSString *caption = match.title.length ? match.title : url.absoluteString;
        NSTextField *title = [NSTextField labelWithString:caption];
        title.font = [NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
        title.lineBreakMode = NSLineBreakByTruncatingTail;
        title.frame = NSMakeRect(14,11,312,20);
        [body addSubview:title];
        [card orderFront:nil];
    });
}
