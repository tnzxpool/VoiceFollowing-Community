#import <Cocoa/Cocoa.h>

@interface Studio : NSObject<NSApplicationDelegate>
@property(strong) NSTask *task;
@property(strong) NSURL *logURL;

@end
@implementation Studio
- (void)fail:(NSString*)msg {
    NSLog(@"%@",msg);
    NSAlert *a=[NSAlert new];
    a.messageText=@"VoiceFollowing Studio";
    a.informativeText=msg;
    [NSApp activateIgnoringOtherApps:YES];
    [a runModal];
    [NSApp terminate:nil];
}
- (void)applicationDidFinishLaunching:(NSNotification *)note {
    NSMenu *bar=[NSMenu new], *menu=[NSMenu new];
    NSMenuItem *appItem=[NSMenuItem new];
    [bar addItem:appItem]; appItem.submenu=menu; NSApp.mainMenu=bar;
    [menu addItemWithTitle:@"Apri Studio" action:@selector(showStudio:) keyEquivalent:@"o"].target=self;
    [menu addItemWithTitle:@"Esci da VoiceFollowing" action:@selector(terminate:) keyEquivalent:@"q"];
    NSFileManager *fm=NSFileManager.defaultManager;
    NSError *err=nil;
    NSURL *base=[fm URLForDirectory:NSApplicationSupportDirectory inDomain:NSUserDomainMask appropriateForURL:nil create:YES error:&err];
    if(!base){[self fail:err.localizedDescription];return;}
    NSURL *dir=[base URLByAppendingPathComponent:@"VoiceFollowing/Studio-1.1.0-RC3-r9"];
    if(![fm fileExistsAtPath:dir.path]) {
        NSURL *temp=[dir.URLByDeletingLastPathComponent URLByAppendingPathComponent:NSUUID.UUID.UUIDString];
        NSURL *payload=[NSBundle.mainBundle.resourceURL URLByAppendingPathComponent:@"Studio"];
        if(![fm createDirectoryAtURL:dir.URLByDeletingLastPathComponent withIntermediateDirectories:YES attributes:nil error:&err] ||
           ![fm copyItemAtURL:payload toURL:temp error:&err] ||
           ![fm moveItemAtURL:temp toURL:dir error:&err]){[self fail:err.localizedDescription];return;}
    }
    self.logURL=[dir URLByAppendingPathComponent:@"Studio.log"];
    if(![fm createFileAtPath:self.logURL.path contents:nil attributes:@{NSFilePosixPermissions:@0600}]){
        [self fail:@"Impossibile creare Studio.log"];return;
    }
    NSFileHandle *log=[NSFileHandle fileHandleForWritingToURL:self.logURL error:&err];
    if(!log){[self fail:err.localizedDescription];return;}
    self.task=[NSTask new];
    self.task.executableURL=[dir URLByAppendingPathComponent:@"VoiceFollowing.command"];
    self.task.currentDirectoryURL=dir;
    NSMutableDictionary *environment = [NSProcessInfo.processInfo.environment mutableCopy];
    environment[@"VF_INSTALL_AUDIO"] = [NSProcessInfo.processInfo.arguments containsObject:@"--install-audio-tools"] ? @"yes" : @"no";
    self.task.environment=environment;
    self.task.standardOutput=log; self.task.standardError=log;
    self.task.terminationHandler=^(NSTask *task){
        dispatch_async(dispatch_get_main_queue(), ^{
            if(task.terminationStatus!=0 && task.terminationReason==NSTaskTerminationReasonExit)
                [self fail:[@"Avvio interrotto. Consulta " stringByAppendingString:self.logURL.path]];
            else [NSApp terminate:nil];
        });
    };
    if(![self.task launchAndReturnError:&err]){[self fail:err.localizedDescription];return;}
}
- (void)showStudio:(id)sender {
    NSString *s=[NSString stringWithContentsOfURL:self.logURL encoding:NSISOLatin1StringEncoding error:nil];
    if(!s)return;
    NSRange r=[s rangeOfString:@"http://127[.]0[.]0[.]1:[0-9]+/" options:NSRegularExpressionSearch];
    if(r.location!=NSNotFound)[NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:[s substringWithRange:r]]];
}
- (BOOL)applicationShouldHandleReopen:(NSApplication*)app hasVisibleWindows:(BOOL)visible {
    [self showStudio:nil];return YES;
}
- (void)applicationWillTerminate:(NSNotification*)note {
    if(self.task.running)[self.task terminate];
}
@end
int main(void){
    @autoreleasepool {
        NSApplication *app=NSApplication.sharedApplication;
        Studio *delegate=[Studio new];
        app.delegate=delegate;
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        [app run];
        return delegate.task.terminationStatus;
    }
}
