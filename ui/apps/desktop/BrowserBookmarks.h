// Bookmarks are independent of Chromium's cache and credential stores.
// Only the selected file is read. Imported HTML is data, never a web page.
static const NSUInteger maxBookmarks = 10000;
static const NSUInteger maxBookmarkBytes = 16 * 1024 * 1024;

static BOOL webURL(NSURL *url) {
    NSString *scheme = url.scheme.lowercaseString;
    return ([scheme isEqual:@"https"] || [scheme isEqual:@"http"])
        && url.host.length && !url.user && !url.password;
}

static void addBookmark(NSMutableOrderedSet *links, NSMutableSet *seen, id name, id address) {
    if (links.count >= maxBookmarks || ![address isKindOfClass:NSString.class]) return;
    NSString *raw = address;
    if (raw.length > 2000 || [raw containsString:@"\\"] ||
        [raw rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location != NSNotFound) return;
    NSURL *url = [NSURL URLWithString:raw];
    if (!webURL(url) || [seen containsObject:url.absoluteString]) return;
    NSString *title = [name isKindOfClass:NSString.class] ? name : @"";
    if (title.length > 300) title = [title substringWithRange:[title rangeOfComposedCharacterSequencesForRange:NSMakeRange(0,300)]];
    title = [[title componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet] componentsJoinedByString:@" "];
    [seen addObject:url.absoluteString];
    [links addObject:@{@"title":title.length ? title : url.host, @"url":url.absoluteString}];
}

static void readTree(id node, NSMutableOrderedSet *links, NSMutableSet *seen, NSUInteger depth) {
    if (depth > 64 || links.count >= maxBookmarks) return;
    if ([node isKindOfClass:NSArray.class]) {
        for (id child in node) readTree(child, links, seen, depth+1);
    } else if ([node isKindOfClass:NSDictionary.class]) {
        NSDictionary *item = node;
        NSDictionary *info = [item[@"URIDictionary"] isKindOfClass:NSDictionary.class] ? item[@"URIDictionary"] : nil;
        addBookmark(links, seen, item[@"name"] ?: info[@"title"] ?: item[@"title"], item[@"url"] ?: item[@"URLString"]);
        if ([item[@"roots"] isKindOfClass:NSDictionary.class])
            readTree([item[@"roots"] allValues], links, seen, depth+1);
        readTree(item[@"children"] ?: item[@"Children"] ?: item[@"bookmarks"], links, seen, depth+1);
    }
}

static NSString *bookmarkText(NSString *raw) {
    for (NSArray *pair in @[@[@"&quot;",@"\""],@[@"&#39;",@"'"],@[@"&lt;",@"<"],@[@"&gt;",@">"],@[@"&amp;",@"&"]])
        raw = [raw stringByReplacingOccurrencesOfString:pair[0] withString:pair[1]];
    return raw;
}

static NSArray *readBookmarks(NSData *data) {
    if (!data.length || data.length > maxBookmarkBytes) return @[];
    NSMutableOrderedSet *links = [NSMutableOrderedSet new];
    NSMutableSet *seen = [NSMutableSet new];
    id tree = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    if (!tree) tree = [NSPropertyListSerialization propertyListWithData:data options:NSPropertyListImmutable format:nil error:nil];
    if (tree) {
        readTree(tree,links,seen,0);
    } else {
        NSString *html = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
        if (!html) return @[];
        NSRegularExpression *anchor = [NSRegularExpression regularExpressionWithPattern:
            @"<a\\s+[^>]*?\\bhref\\s*=\\s*([\"'])([^\"'<>]+)\\1[^>]*>([^<]*)</a\\s*>"
            options:NSRegularExpressionCaseInsensitive error:nil];
        [anchor enumerateMatchesInString:html options:0 range:NSMakeRange(0,html.length)
            usingBlock:^(NSTextCheckingResult *result, NSMatchingFlags flags, BOOL *stop) {
                if (result) addBookmark(links,seen,bookmarkText([html substringWithRange:[result rangeAtIndex:3]]),
                    bookmarkText([html substringWithRange:[result rangeAtIndex:2]]));
                *stop = links.count >= maxBookmarks;
            }];
    }
    return links.array;
}

static NSURL *bookmarkStore(void) {
    NSURL *support = [NSFileManager.defaultManager URLsForDirectory:NSApplicationSupportDirectory inDomains:NSUserDomainMask].firstObject;
    return [support URLByAppendingPathComponent:@"Waja/Browser/Bookmarks.json"];
}

static BOOL saveBookmarks(NSArray *items, NSURL *store) {
    NSFileManager *fm = NSFileManager.defaultManager;
    if (![fm createDirectoryAtURL:store.URLByDeletingLastPathComponent withIntermediateDirectories:YES
            attributes:@{NSFilePosixPermissions:@0700} error:nil]) return NO;
    NSData *data = [NSJSONSerialization dataWithJSONObject:items options:0 error:nil];
    return data.length && data.length <= maxBookmarkBytes && [data writeToURL:store options:NSDataWritingAtomic error:nil]
        && [fm setAttributes:@{NSFilePosixPermissions:@0600} ofItemAtPath:store.path error:nil];
}

static NSArray *savedBookmarks(NSURL *store) {
    if (![NSFileManager.defaultManager fileExistsAtPath:store.path]) return @[];
    NSData *data = [NSData dataWithContentsOfURL:store];
    if (!data.length) return nil;
    id saved = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    if (![saved isKindOfClass:NSArray.class]) return nil;
    NSArray *valid = readBookmarks(data);
    return valid.count == [saved count] ? valid : nil;
}

static NSArray *mergedBookmarks(NSArray *old, NSArray *incoming) {
    NSMutableOrderedSet *links = [NSMutableOrderedSet orderedSetWithArray:old];
    NSMutableSet *seen = [NSMutableSet setWithArray:[old valueForKey:@"url"]];
    readTree(incoming,links,seen,0);
    return links.array;
}

static void bookmarkMessage(NSString *title, NSString *detail) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = title;
    alert.informativeText = detail;
    [alert runModal];
}

static void bookmarkFailure(BOOL thai) {
    bookmarkMessage(thai ? @"บันทึกบุ๊กมาร์กไม่ได้" : @"Bookmark storage unavailable",
                    thai ? @"ตรวจสอบพื้นที่ว่างและสิทธิ์ในโฟลเดอร์ Waja" : @"Check free space and permissions in Waja’s folder.");
}

static void importBookmarks(NSURL *source, BOOL thai) {
    NSNumber *size = nil, *regular = nil;
    [source getResourceValue:&size forKey:NSURLFileSizeKey error:nil];
    [source getResourceValue:&regular forKey:NSURLIsRegularFileKey error:nil];
    if (!regular.boolValue || size.unsignedLongLongValue > maxBookmarkBytes) {
        bookmarkMessage(thai ? @"เลือกไฟล์ขนาดไม่เกิน 16 MB" : @"Choose a file up to 16 MB", @"HTML · JSON · plist");
        return;
    }
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0), ^{
        NSArray *incoming = readBookmarks([NSData dataWithContentsOfURL:source]);
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!incoming.count) {
                bookmarkMessage(thai ? @"ไม่พบบุ๊กมาร์กที่อ่านได้" : @"No readable bookmarks",
                    thai ? @"เลือกไฟล์บุ๊กมาร์ก HTML, JSON หรือ plist ที่มีลิงก์ HTTP หรือ HTTPS" :
                    @"Choose a bookmarks HTML, JSON or plist file containing HTTP or HTTPS links.");
                return;
            }
            NSURL *store = bookmarkStore();
            NSArray *old = savedBookmarks(store);
            if (!old) { bookmarkFailure(thai); return; }
            NSArray *all = mergedBookmarks(old,incoming);
            NSUInteger count = all.count-old.count;
            if (count && !saveBookmarks(all,store)) { bookmarkFailure(thai); return; }
            bookmarkMessage(thai ? @"นำเข้าบุ๊กมาร์กแล้ว" : @"Bookmarks imported",
                [NSString stringWithFormat:thai ? @"เพิ่ม %lu รายการ · รวม %lu รายการ\nข้ามลิงก์ซ้ำ เก็บได้สูงสุด 10,000 รายการ" :
                @"Added %lu · %lu saved\nDuplicates skipped. Up to 10,000 bookmarks.",(unsigned long)count,(unsigned long)all.count]);
        });
    });
}

static void chooseBookmarks(NSString *browser, BOOL thai) {
    NSDictionary *paths = @{@"safari":@"Library/Safari", @"edge":@"Library/Application Support/Microsoft Edge",
                            @"chrome":@"Library/Application Support/Google/Chrome"};
    NSString *relative = paths[browser];
    if (relative) {
        NSString *root = [NSHomeDirectory() stringByAppendingPathComponent:relative];
        NSMutableArray<NSURL *> *profiles = [NSMutableArray new];
        NSFileManager *fm = NSFileManager.defaultManager;
        if ([browser isEqual:@"safari"]) {
            NSString *path = [root stringByAppendingPathComponent:@"Bookmarks.plist"];
            if ([fm isReadableFileAtPath:path]) [profiles addObject:[NSURL fileURLWithPath:path]];
        } else {
            for (NSString *profile in [[fm contentsOfDirectoryAtPath:root error:nil] sortedArrayUsingSelector:@selector(compare:)]) {
                if (![profile isEqual:@"Default"] && ![profile hasPrefix:@"Profile "]) continue;
                NSString *path = [[root stringByAppendingPathComponent:profile] stringByAppendingPathComponent:@"Bookmarks"];
                if ([fm isReadableFileAtPath:path]) [profiles addObject:[NSURL fileURLWithPath:path]];
            }
        }
        if (profiles.count) {
            NSAlert *alert = [NSAlert new];
            alert.messageText = thai ? @"นำเข้าบุ๊กมาร์กจากโปรไฟล์นี้หรือไม่" : @"Import bookmarks from this profile?";
            alert.informativeText = relative.lastPathComponent;
            NSPopUpButton *choices = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(0,0,300,28)];
            for (NSURL *url in profiles) [choices addItemWithTitle:url.URLByDeletingLastPathComponent.lastPathComponent];
            alert.accessoryView = choices;
            [alert addButtonWithTitle:thai ? @"นำเข้า" : @"Import"];
            [alert addButtonWithTitle:thai ? @"เลือกไฟล์…" : @"Choose file…"];
            [alert addButtonWithTitle:thai ? @"ยกเลิก" : @"Cancel"];
            NSModalResponse response = [alert runModal];
            if (response == NSAlertFirstButtonReturn) { importBookmarks(profiles[choices.indexOfSelectedItem],thai); return; }
            if (response != NSAlertSecondButtonReturn) return;
        }
    }
    NSOpenPanel *panel = NSOpenPanel.openPanel;
    panel.message = thai ? @"เลือกไฟล์บุ๊กมาร์ก HTML, JSON หรือ plist ที่ส่งออกไว้" :
        @"Choose an exported HTML, JSON or plist bookmarks file.";
    panel.prompt = thai ? @"นำเข้า" : @"Import";
    [panel beginWithCompletionHandler:^(NSModalResponse result) {
        if (result == NSModalResponseOK) importBookmarks(panel.URL,thai);
    }];
}

@interface WajaBookmarks : NSObject<NSTableViewDataSource,NSTableViewDelegate,NSSearchFieldDelegate>
@property(nonatomic, strong) NSArray *all, *filtered;
@property(nonatomic, strong) NSTableView *table;
@end
@implementation WajaBookmarks
- (NSInteger)numberOfRowsInTableView:(NSTableView *)table { return _filtered.count; }
- (id)tableView:(NSTableView *)table objectValueForTableColumn:(NSTableColumn *)column row:(NSInteger)row {
    return _filtered[row][column.identifier];
}
- (void)controlTextDidChange:(NSNotification *)notice {
    NSString *query = [notice.object stringValue];
    _filtered = query.length ? [_all filteredArrayUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(NSDictionary *entry, NSDictionary *bindings) {
        return [entry[@"title"] localizedCaseInsensitiveContainsString:query] || [entry[@"url"] localizedCaseInsensitiveContainsString:query];
    }]] : _all;
    [_table deselectAll:nil];
    [_table reloadData];
}
- (void)show:(BOOL)thai fromSettings:(BOOL)settings {
    NSURL *store = bookmarkStore();
    _all = savedBookmarks(store);
    if (!_all) { bookmarkFailure(thai); return; }
    NSString *label = thai ? @"บุ๊กมาร์กที่นำเข้า" : @"Imported bookmarks";
    if (!_all.count) {
        bookmarkMessage(label,thai ? @"นำเข้าบุ๊กมาร์กได้ที่การตั้งค่า → เบราว์เซอร์" : @"Import bookmarks in Settings → Browser.");
        return;
    }
    _filtered = _all;
    NSAlert *alert = [NSAlert new];
    alert.messageText = label;
    NSView *container = [[NSView alloc] initWithFrame:NSMakeRect(0,0,540,330)];
    NSSearchField *search = [[NSSearchField alloc] initWithFrame:NSMakeRect(0,300,540,26)];
    search.delegate = self;
    search.placeholderString = thai ? @"ค้นหาชื่อหรือ URL" : @"Search by title or URL";
    [container addSubview:search];
    NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(0,0,540,290)];
    scroll.hasVerticalScroller = YES;
    _table = [[NSTableView alloc] initWithFrame:scroll.bounds];
    for (NSString *key in @[@"title",@"url"]) {
        NSTableColumn *column = [[NSTableColumn alloc] initWithIdentifier:key];
        column.width = [key isEqual:@"title"] ? 198 : 318;
        column.title = [key isEqual:@"title"] ? (thai ? @"ชื่อ" : @"Title") : @"URL";
        [_table addTableColumn:column];
    }
    _table.usesAlternatingRowBackgroundColors = YES;
    _table.rowHeight = 26;
    _table.dataSource = self;
    scroll.documentView = _table;
    [container addSubview:scroll];
    alert.accessoryView = container;
    [alert addButtonWithTitle:thai ? @"เปิด" : @"Open"];
    [alert addButtonWithTitle:thai ? @"ปิด" : @"Close"];
    [alert addButtonWithTitle:thai ? @"ลบ" : @"Remove"];
    alert.window.initialFirstResponder = search;
    for (;;) {
        NSModalResponse result = [alert runModal];
        if (result == NSAlertSecondButtonReturn || result < NSAlertFirstButtonReturn) return;
        if (_table.selectedRow < 0) { NSBeep(); continue; }
        NSDictionary *entry = _filtered[_table.selectedRow];
        if (result == NSAlertFirstButtonReturn) {
            chrome([(settings ? @"bookmark " : @"open ") stringByAppendingString:entry[@"url"]]);
            return;
        }
        if (result != NSAlertThirdButtonReturn) return;
        NSMutableArray *updated = [savedBookmarks(store) mutableCopy];
        [updated removeObject:entry];
        if (!updated || !saveBookmarks(updated,store)) { bookmarkFailure(thai); return; }
        _all = updated;
        if (!_all.count) return;
        [self controlTextDidChange:[NSNotification notificationWithName:@"filter" object:search]];
    }
}
@end

static void bookmarkAction(NSString *source, BOOL thai) {
    if ([source isEqual:@"manage"]) [[WajaBookmarks new] show:thai fromSettings:YES];
    else chooseBookmarks(source,thai);
}
