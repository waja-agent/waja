// Only fabricated bookmarks and a temporary, private destination.
#import <AppKit/AppKit.h>
static void chrome(NSString *action) { NSCAssert(NO,@"No UI in the parser test"); }
#import "../BrowserBookmarks.h"

int main(int argc, char **argv) {
    @autoreleasepool {
        NSCAssert(argc == 2, @"Expected a temporary directory");
        (void)bookmarkAction;
        NSDictionary *edge = @{@"roots":@{@"bookmark_bar":@{@"children":@[
            @{@"type":@"url", @"name":@"One", @"url":@"https://one.example/"},
            @{@"type":@"folder", @"children":@[
                @{@"url":@"file:///etc/passwd"}, @{@"url":@"https://user:pass@two.example/"},
                @{@"url":@"javascript:void(0)"}, @{@"url":@"https://one.example/"},
                @{@"url":@"https://two.example/", @"name":@"สอง"}, @{@"url":@2}]}]}}};
        NSArray *items = readBookmarks([NSJSONSerialization dataWithJSONObject:edge options:0 error:nil]);
        NSCAssert(items.count == 2 && [items[1][@"title"] isEqual:@"สอง"],@"Chromium folders and URL restrictions");
        NSDictionary *safari = @{@"Children":@[@{@"URLString":@"https://apple.example/",@"URIDictionary":@{@"title":@"Safari"}}]};
        NSData *plist = [NSPropertyListSerialization dataWithPropertyList:safari format:NSPropertyListBinaryFormat_v1_0 options:0 error:nil];
        items = mergedBookmarks(items,readBookmarks(plist));
        NSCAssert(items.count == 3 && [items[2][@"title"] isEqual:@"Safari"],@"Safari");
        NSString *html = @"<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DT><A HREF=\"https://docs.example/?a=1&amp;b=2\" ADD_DATE=\"12\">A &amp; B</A>\n"
            @"<a href='https://two.example/'>Duplicate</a><a href='data:text/plain,abc'>Block</a>";
        items = mergedBookmarks(items,readBookmarks([html dataUsingEncoding:NSUTF8StringEncoding]));
        NSCAssert(items.count == 4 && [items[3][@"url"] isEqual:@"https://docs.example/?a=1&b=2"],@"HTML import");
        NSCAssert([items[3][@"title"] isEqual:@"A & B"],@"Title");
        NSURL *store = [[NSURL fileURLWithPath:@(argv[1])] URLByAppendingPathComponent:@"Browser/Bookmarks.json"];
        NSCAssert(saveBookmarks(items,store) && [savedBookmarks(store) isEqual:items],@"Reload");
        NSCAssert(saveBookmarks(@[],store) && !savedBookmarks(store).count,@"Remove");
        NSCAssert(!readBookmarks([@"not bookmarks" dataUsingEncoding:NSUTF8StringEncoding]).count,@"Malformed file");
    }
    return 0;
}
