// WajaBrowser implementation. Each tab owns a live CEF browser, including
// its native view, navigation stack, form and scroll position.
- (NSBox *)separator {
    NSBox *line = [NSBox new];
    line.boxType = NSBoxSeparator;
    [self addSubview:line];
    return line;
}
- (void)setupChrome {
    _tabs = [NSMutableArray array];
    _history = [NSMutableArray array];
    _recent = [NSMutableArray array];
    _strip = [NSScrollView new];
    _strip.drawsBackground = NO;
    _strip.automaticallyAdjustsContentInsets = NO;
    _strip.contentInsets = NSEdgeInsetsZero;
    _strip.documentView = [NSView new];
    _strip.horizontalScrollElasticity = NSScrollElasticityAllowed;
    _add = [self button:@"plus" label:(_thai ? @"แท็บใหม่" : @"New tab") action:@selector(newTab:)];
    _expand = [self button:@"arrow.up.left.and.arrow.down.right" label:(_thai ? @"ขยายหรือคืนขนาด" : @"Expand or restore") action:@selector(panelAction:)];
    _fold = [self button:@"sidebar.right" label:(_thai ? @"พับแผง" : @"Hide panel") action:@selector(panelAction:)];
    _files = [self button:@"folder" label:(_thai ? @"ไฟล์" : @"Files") action:@selector(panelAction:)];
    _more = [self button:@"ellipsis" label:(_thai ? @"เมนู" : @"More") action:@selector(options:)];
    _paste = [self button:@"doc.on.clipboard" label:(_thai ? @"วางที่อยู่เว็บ" : @"Paste address") action:@selector(pasteAddress:)];
    _ask = [self button:@"bubble.left" label:(_thai ? @"ถาม Waja" : @"Ask Waja") action:@selector(panelAction:)];
    _ask.imagePosition = NSImageLeading;
    _ask.font = [NSFont systemFontOfSize:12];
    _notice = [NSTextField wrappingLabelWithString:@""];
    _notice.textColor = NSColor.secondaryLabelColor;
    _notice.alignment = NSTextAlignmentCenter;
    _notice.hidden = YES;
    _home = [NSView new];
    _pill = [NSView new];
    _pill.wantsLayer = YES;
    _pill.layer.borderWidth = 1;
    _address.bezeled = NO;
    _address.drawsBackground = NO;
    _address.focusRingType = NSFocusRingTypeNone;
    _searchIcon = [NSImageView imageViewWithImage:[NSImage imageWithSystemSymbolName:@"magnifyingglass" accessibilityDescription:nil]];
    _searchIcon.contentTintColor = NSColor.secondaryLabelColor;
    _openLabel = [NSTextField labelWithString:(_thai ? @"เปิด" : @"Open")];
    _suggested = [NSTextField labelWithString:(_thai ? @"แนะนำ" : @"Suggested")];
    for (NSTextField *label in @[_openLabel,_suggested]) {
        label.textColor = NSColor.secondaryLabelColor;
        [_home addSubview:label];
    }
    NSMutableArray *items = [NSMutableArray array];
    _tileIcons = [NSMutableArray array];
    _tileNames = [NSMutableArray array];
    NSArray *names = _thai ? @[@"แชท",@"ไฟล์",@"วาง URL",@"เว็บไซต์"] : @[@"Side chat",@"Files",@"Paste URL",@"Page"];
    for (NSString *symbol in @[@"bubble.left",@"folder",@"doc.on.clipboard",@"globe"]) {
        NSButton *tile = [self button:symbol label:names[items.count] action:@selector(quick:)];
        tile.title = tile.toolTip;
        tile.tag = items.count;
        tile.font = [NSFont systemFontOfSize:12];
        tile.imagePosition = NSNoImage;
        NSImageView *glyph = [NSImageView imageViewWithImage:tile.image];
        glyph.frame = NSMakeRect(12,49,18,18);
        glyph.contentTintColor = NSColor.labelColor;
        [_home addSubview:glyph];
        [_tileIcons addObject:glyph];
        tile.title = @"";
        NSTextField *caption = [NSTextField labelWithString:tile.toolTip];
        caption.font = [NSFont systemFontOfSize:12];
        caption.lineBreakMode = NSLineBreakByTruncatingTail;
        [_home addSubview:caption];
        [_tileNames addObject:caption];
        tile.wantsLayer = YES;
        tile.layer.cornerRadius = 12;
        [items addObject:tile];
        [_home addSubview:tile];
    }
    _tiles = items;
    for (NSView *view in @[_strip,_add,_expand,_fold,_files,_home,_back,_forward,_reload,_ask,_pill,_searchIcon,_address,_paste,_external,_more,_notice])
        [self addSubview:view];
    _line = [self separator];
    _rule = [self separator];
    [self newTab:nil];
}
- (void)viewDidChangeEffectiveAppearance {
    [super viewDidChangeEffectiveAppearance];
    self.needsLayout = YES;
}
- (void)setTabCaption:(WajaTab *)tab {
    NSString *full = tab.title.length ? tab.title : (_thai ? @"แท็บใหม่" : @"New tab");
    NSString *name = full;
    CGFloat available = MAX(22,tab.button.frame.size.width-(tab==_active ? 57 : 33));
    NSDictionary *attrs = @{NSFontAttributeName:tab.button.font};
    if ([name sizeWithAttributes:attrs].width > available) {
        NSUInteger n = MIN(64,name.length);
        do {
            n--;
            name = [[full substringWithRange:[full rangeOfComposedCharacterSequencesForRange:NSMakeRange(0,n)]] stringByAppendingString:@"…"];
        } while (n && [name sizeWithAttributes:attrs].width > available);
    }
    tab.button.title = [@"  " stringByAppendingString:name];
    tab.button.accessibilityLabel = full;
}
- (void)layout {
    [super layout];
    CGFloat w = self.bounds.size.width, h = self.bounds.size.height;
    if (w < 1 || h < 1) return;
    NSPoint origin = [self convertPoint:NSMakePoint(0,h) toView:nil];
    CGFloat inset = origin.x < 70 && origin.y > self.window.frame.size.height-30 ? 78 : 6;
    CGFloat span = MAX(60,w-inset-130);
    CGFloat tw = MIN(224,MAX(98,floor(span/MAX(1,_tabs.count))));
    CGFloat length = tw*_tabs.count, visible = MIN(span,length);
    _files.frame = NSMakeRect(inset,h-38,26,30);
    _strip.frame = NSMakeRect(inset+29,h-40,visible,34);
    [_strip.documentView setFrame:NSMakeRect(0,0,length,34)];
    CGFloat x = 0;
    for (WajaTab *tab in _tabs) {
        tab.button.frame = NSMakeRect(x+1,2,tw-2,30);
        [self setTabCaption:tab];
        tab.button.layer.backgroundColor = (tab==_active ? NSColor.quaternaryLabelColor : NSColor.clearColor).CGColor;
        tab.button.contentTintColor = tab==_active ? NSColor.labelColor : NSColor.secondaryLabelColor;
        tab.close.frame = NSMakeRect(x+tw-24,6,20,22);
        tab.close.hidden = tab!=_active;
        x += tw;
    }
    if (_revealTab) { [_active.button scrollRectToVisible:_active.button.bounds]; _revealTab = NO; }
    _add.frame = NSMakeRect(inset+visible+30,h-38,29,30);
    _expand.frame = NSMakeRect(w-65,h-38,28,30);
    _fold.frame = NSMakeRect(w-34,h-38,28,30);
    _line.frame = NSMakeRect(0,h-46,w,1);
    BOOL blank = _page.hidden;
    for (NSView *v in @[_back,_forward,_reload,_ask,_external,_paste,_more,_rule]) v.hidden = blank;
    _home.hidden = !blank;
    CGFloat ww = MIN(576,MAX(100,w-48)), left = floor((w-ww)/2);
    CGFloat top = MIN(h-56,MAX(170,h*.65));
    _home.frame = NSMakeRect(left,top-332,ww,278);
    _openLabel.frame = NSMakeRect(0,234,ww,20);
    CGFloat tileWidth = (ww-24)/4;
    for (NSButton *tile in _tiles) {
        tile.frame = NSMakeRect((tileWidth+8)*tile.tag,134,tileWidth,86);
        _tileIcons[tile.tag].frame = NSMakeRect(tile.frame.origin.x+13,182,17,17);
        _tileNames[tile.tag].frame = NSMakeRect(tile.frame.origin.x+13,149,tileWidth-16,18);
        tile.layer.backgroundColor = NSColor.quaternaryLabelColor.CGColor;
    }
    _suggested.hidden = !_recent.count;
    _suggested.frame = NSMakeRect(0,92,ww,20);
    CGFloat y = 49;
    for (NSButton *item in _recent) {
        item.frame = NSMakeRect(0,y,ww,38);
        y -= 40;
    }
    _notice.frame = NSMakeRect(8,blank ? top-72 : h/2,w-16,20);
    _pill.layer.backgroundColor = NSColor.controlBackgroundColor.CGColor;
    _pill.layer.borderColor = NSColor.separatorColor.CGColor;
    _pill.layer.cornerRadius = blank ? 23 : 16;
    _searchIcon.hidden = !blank;
    _address.alignment = blank ? NSTextAlignmentLeft : NSTextAlignmentCenter;
    _address.placeholderString = blank ? (_thai ? @"ค้นหาเว็บหรือใส่ URL" : @"Search the web or enter a URL") : @"https://";
    if (blank) {
        _pill.frame = NSMakeRect(left,top-46,ww,46);
        _searchIcon.frame = NSMakeRect(left+14,top-32,18,18);
        _address.frame = NSMakeRect(left+38,top-34,ww-54,20);
    } else {
        CGFloat yy = h-85;
        _back.frame = NSMakeRect(6,yy,26,31);
        _forward.frame = NSMakeRect(33,yy,26,31);
        _reload.frame = NSMakeRect(60,yy,26,31);
        _ask.title = w>515 ? _ask.toolTip : @"";
        CGFloat askWidth = w>515 ? 98 : 28;
        _ask.frame = NSMakeRect(89,yy,askWidth,31);
        _paste.hidden = w < 530;
        _paste.frame = NSMakeRect(w-93,yy,28,31);
        _external.frame = NSMakeRect(w-64,yy,28,31);
        _more.frame = NSMakeRect(w-34,yy,28,31);
        _pill.frame = NSMakeRect(94+askWidth,yy,MAX(48,w-askWidth-(_paste.hidden ? 164 : 193)),32);
        _address.frame = NSInsetRect(_pill.frame,10,6);
    }
    _rule.frame = NSMakeRect(0,h-93,w,1);
    CGFloat pw = _deviceWidth ? MIN(w,_deviceWidth) : w;
    _page.frame = NSMakeRect(floor((w-pw)/2),0,pw,MAX(1,h-93));
}
- (void)rebuildSuggestions {
    for (NSView *item in _recent) [item removeFromSuperview];
    [_recent removeAllObjects];
    for (NSURL *url in _history) {
        NSButton *item = [self button:@"globe" label:url.absoluteString action:@selector(suggest:)];
        item.title = [@"    " stringByAppendingString:url.host];
        if (url.port) item.title = [item.title stringByAppendingFormat:@":%@",url.port];
        if (url.path.length > 1) item.title = [item.title stringByAppendingString:url.path];
        item.cell.lineBreakMode = NSLineBreakByTruncatingTail;
        item.imagePosition = NSImageLeading;
        item.alignment = NSTextAlignmentLeft;
        item.tag = _recent.count;
        [_home addSubview:item];
        [_recent addObject:item];
        if (_recent.count == 2) break;
    }
}
- (void)suggest:(NSButton *)sender { [self openTarget:sender.toolTip]; }
- (void)quick:(NSButton *)sender {
    switch (sender.tag) {
        case 0: chrome(@"fold"); break;
        case 1: chrome(@"files"); break;
        case 2: [self pasteAddress:nil]; break;
        case 3: [_address selectText:nil]; break;
    }
}
- (void)panelAction:(id)sender {
    if (sender==_ask && _url) chrome([@"ask " stringByAppendingString:_url.absoluteString]);
    else if (sender==_files) chrome(@"files");
    else if (sender==_fold) chrome(@"fold");
    else if (sender==_expand) chrome(@"expand");
}
- (void)activate:(WajaTab *)tab {
    if (!tab || _active == tab) return;
    if (_active) {
        if (self == controlledPane || ticket) detachControl();
        [self.window makeFirstResponder:nil];
        _page.hidden = YES;
    }
    _active = tab;
    _browser = tab.browser;
    _page = tab.page;
    _page.hidden = !_browser;
    _url = tab.url;
    _address.stringValue = _url.absoluteString ?: @"";
    _notice.hidden = YES;
    _external.enabled = _reload.enabled = !!_browser;
    _back.enabled = _forward.enabled = NO;
    _revealTab = YES;
    if (!_browser) [self rebuildSuggestions];
    self.needsLayout = YES;
    [self layoutSubtreeIfNeeded];
    [self updateBar];
}
- (void)selectTab:(NSButton *)sender {
    for (WajaTab *tab in _tabs) if (tab.button == sender) { [self activate:tab]; return; }
}
- (void)newTab:(id)sender {
    WajaTab *tab = [WajaTab new];
    tab.page = [NSView new];
    [self addSubview:tab.page positioned:NSWindowBelow relativeTo:_home];
    tab.button = [self button:@"globe" label:(_thai ? @"แท็บใหม่" : @"New tab") action:@selector(selectTab:)];
    tab.button.title = tab.button.toolTip;
    tab.button.imagePosition = NSImageLeading;
    tab.button.alignment = NSTextAlignmentLeft;
    tab.button.font = [NSFont systemFontOfSize:12];
    tab.button.cell.lineBreakMode = NSLineBreakByTruncatingTail;
    tab.button.contentTintColor = NSColor.labelColor;
    tab.button.wantsLayer = YES;
    tab.button.layer.cornerRadius = 8;
    tab.close = [self button:@"xmark" label:(_thai ? @"ปิดแท็บ" : @"Close tab") action:@selector(closeTab:)];
    [_strip.documentView addSubview:tab.button];
    [_strip.documentView addSubview:tab.close];
    [_tabs addObject:tab];
    [self activate:tab];
    if (self.window) [_address selectText:nil];
}
- (void)releaseTab:(WajaTab *)tab {
    cef_browser_t *browser = tab.browser;
    if (snapshotTab == tab) clearSnapshot();
    if (browser) {
        cef_browser_host_t *host = browser->get_host(browser);
        if (host) host->close_browser(host,1);
        DROP(host);
        DROP(browser);
        tab.browser = NULL;
    }
    [tab.page removeFromSuperview];
    [tab.button removeFromSuperview];
    [tab.close removeFromSuperview];
}
- (void)closeTab:(id)sender {
    WajaTab *old = _active;
    NSUInteger index = [_tabs indexOfObject:old];
    [_tabs removeObject:old];
    if (_tabs.count) [self activate:_tabs[MIN(index,_tabs.count-1)]];
    else [self newTab:nil];
    [self releaseTab:old];
}
- (void)openTarget:(NSString *)target {
    for (WajaTab *tab in _tabs) {
        if ([tab.url.absoluteString isEqual:target]) { [self activate:tab]; return; }
    }
    if (_browser) [self newTab:nil];
    [self.window makeFirstResponder:nil];
    _address.stringValue = target;
    [self visit:_address];
}
- (NSURL *)destination:(NSString *)value {
    if (!value.length || [value hasPrefix:@"/"] || [value hasPrefix:@"~"]) return nil;
    if ([value containsString:@"://"]) return [NSURL URLWithString:value];
    if ([value containsString:@"@"] || [value hasPrefix:@"."]) return nil;
    NSString *host = [value componentsSeparatedByString:@"/"].firstObject;
    BOOL local = [host isEqual:@"localhost"] || [host hasPrefix:@"localhost:"] || [host hasPrefix:@"127.0.0.1"] || [host hasPrefix:@"[::1]"];
    if (local || ([host containsString:@"."] && ![host containsString:@" "])) {
        return [NSURL URLWithString:[(local ? @"http://" : @"https://") stringByAppendingString:value]];
    }
    if ([value containsString:@":"]) return nil;
    NSURLComponents *search = [NSURLComponents componentsWithString:@"https://www.google.com/search"];
    search.queryItems = @[[NSURLQueryItem queryItemWithName:@"q" value:value]];
    return search.URL;
}
- (void)findText:(id)sender {
    NSAlert *alert = [NSAlert new];
    alert.messageText = _thai ? @"ค้นหาในหน้า" : @"Find in page";
    NSTextField *field = [[NSTextField alloc] initWithFrame:NSMakeRect(0,0,260,26)];
    alert.accessoryView = field;
    alert.window.initialFirstResponder = field;
    [alert addButtonWithTitle:(_thai ? @"ค้นหา" : @"Find")];
    [alert addButtonWithTitle:(_thai ? @"ยกเลิก" : @"Cancel")];
    [alert beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse response){
        if (!self->_browser) return;
        cef_browser_host_t *host = self->_browser->get_host(self->_browser);
        if (!host) return;
        if (response == NSAlertFirstButtonReturn && field.stringValue.length) {
            __attribute__((objc_precise_lifetime)) NSMutableData *storage = [NSMutableData data];
            cef_string_t term = borrowed(storage,field.stringValue);
            host->find(host,&term,1,0,0);
        } else host->stop_finding(host,1);
        DROP(host);
    }];
}
- (void)choose:(NSMenuItem *)item {
    if (item.tag == 9) { [[WajaBookmarks new] show:_thai fromSettings:NO]; return; }
    if (item.representedObject) { [self openTarget:item.representedObject]; return; }
    if (!_browser) return;
    cef_browser_host_t *host = _browser->get_host(_browser);
    if (!host) return;
    switch (item.tag) {
        case 0: [self findText:item]; break;
        case 1: host->print(host); break;
        case 2: host->set_zoom_level(host,host->get_zoom_level(host)-1); break;
        case 3: host->set_zoom_level(host,0); break;
        case 4: host->set_zoom_level(host,host->get_zoom_level(host)+1); break;
        case 5: _deviceWidth = _deviceWidth ? 0 : 390; self.needsLayout = YES; break;
        case 6: captureTab(self,_active,YES); break;
        case 7: [NSPasteboard.generalPasteboard clearContents];
                [NSPasteboard.generalPasteboard setString:_url.absoluteString forType:NSPasteboardTypeString]; break;
        case 8: [_history removeAllObjects]; [self rebuildSuggestions]; break;
    }
    DROP(host);
}
- (void)options:(NSButton *)sender {
    if (!_browser || !_url) return;
    NSMenu *menu = [NSMenu new];
    NSString *device = _deviceWidth ? (_thai ? @"ความกว้างปกติ" : @"Restore width") : (_thai ? @"มุมมองมือถือ" : @"Mobile width");
    NSArray *labels = _thai ? @[@"ค้นหาในหน้า",@"พิมพ์",@"ซูมออก",@"คืนขนาด 100%",@"ซูมเข้า",device,@"บันทึกภาพหน้าเว็บ…",@"คัดลอก URL",@"ล้างประวัติแท็บ"]
        : @[@"Find in page…",@"Print…",@"Zoom out    −",@"Reset zoom    100%",@"Zoom in    +",device,@"Take a screenshot…",@"Copy URL",@"Clear recent history"];
    for (NSUInteger i=0; i<labels.count; i++) {
        if (i==2 || i==5 || i==8) [menu addItem:NSMenuItem.separatorItem];
        NSMenuItem *item = [menu addItemWithTitle:labels[i] action:@selector(choose:) keyEquivalent:@""];
        item.tag = i;
        item.target = self;
    }
    NSMenuItem *saved = [menu addItemWithTitle:(_thai ? @"บุ๊กมาร์ก…" : @"Bookmarks…") action:@selector(choose:) keyEquivalent:@""];
    saved.target = self;
    saved.tag = 9;
    NSMenu *history = [NSMenu new];
    for (NSURL *url in _history) {
        NSMenuItem *item = [history addItemWithTitle:url.absoluteString action:@selector(choose:) keyEquivalent:@""];
        item.representedObject = url.absoluteString;
        item.target = self;
    }
    [menu addItemWithTitle:(_thai ? @"ประวัติแท็บ" : @"History") action:nil keyEquivalent:@""].submenu = history;
    [menu popUpMenuPositioningItem:nil atLocation:NSMakePoint(MAX(0,self.bounds.size.width-menu.size.width-6),NSMinY(sender.frame)) inView:self];
}
