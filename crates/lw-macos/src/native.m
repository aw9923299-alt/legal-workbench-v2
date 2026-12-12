#import <AppKit/AppKit.h>
#import <Security/Security.h>
#import <UserNotifications/UserNotifications.h>
#import <stdatomic.h>

// Never fall back to an unprotected file, or replace a missing/inaccessible key.
static int lw_secret(unsigned char *out, int create, NSString *service, NSString *account) {
 @autoreleasepool {
  NSDictionary *base=@{(__bridge id)kSecClass:(__bridge id)kSecClassGenericPassword,
    (__bridge id)kSecAttrService:service,(__bridge id)kSecAttrAccount:account};
  NSMutableDictionary *q=[base mutableCopy];
  q[(__bridge id)kSecReturnData]=@YES;
  q[(__bridge id)kSecUseAuthenticationUI]=(__bridge id)kSecUseAuthenticationUIFail;
  CFTypeRef data=NULL;
  OSStatus s=SecItemCopyMatching((__bridge CFDictionaryRef)q,&data);
  if(s==errSecItemNotFound && create){
    if(SecRandomCopyBytes(kSecRandomDefault,32,out)!=errSecSuccess)return -1;
    NSMutableDictionary *add=[base mutableCopy];
    add[(__bridge id)kSecValueData]=[NSData dataWithBytes:out length:32];
    add[(__bridge id)kSecAttrAccessible]=(__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly;
    s=SecItemAdd((__bridge CFDictionaryRef)add,NULL);
    return s==errSecDuplicateItem?lw_secret(out,0,service,account):s;
  }
  if(s!=errSecSuccess)return s;
  NSData *d=CFBridgingRelease(data);
  if(d.length!=32)return -1;
  memcpy(out,d.bytes,32);return 0;
 }
}
int lw_kek(unsigned char *out,int create){
 return lw_secret(out,create,@"local.legal-workbench.v2",@"vault-kek-v1");
}
int lw_ledger_key(unsigned char *out,int staging){
 return lw_secret(out,1,staging?@"local.legal-workbench.v2.staging":@"local.legal-workbench.v2",@"ledger-checkpoint-ed25519-v1");
}
typedef void (*Callback)(int,const char *);
static Callback notify;
@interface LWDelegate : NSObject<UNUserNotificationCenterDelegate>
@end
@implementation LWDelegate
-(void)userNotificationCenter:(UNUserNotificationCenter *)center didReceiveNotificationResponse:(UNNotificationResponse *)r withCompletionHandler:(void (^)(void))done{
 if(notify) notify(2,r.notification.request.identifier.UTF8String);
 done();
}
-(void)userNotificationCenter:(UNUserNotificationCenter *)center willPresentNotification:(UNNotification *)notification withCompletionHandler:(void (^)(UNNotificationPresentationOptions))done{
 done(UNNotificationPresentationOptionBanner|UNNotificationPresentationOptionSound);
}
@end
static LWDelegate *delegate;
static atomic_bool ready;
void lw_start(Callback cb){
 @autoreleasepool{
 notify=cb;
 NSNotificationCenter *center=[NSWorkspace sharedWorkspace].notificationCenter;
 [center addObserverForName:NSWorkspaceWillSleepNotification object:nil queue:nil usingBlock:^(NSNotification *__unused n){cb(0,NULL);}];
 [center addObserverForName:NSWorkspaceDidWakeNotification object:nil queue:nil usingBlock:^(NSNotification *__unused n){cb(1,NULL);}];
 if(NSBundle.mainBundle.bundleIdentifier){
 delegate=[LWDelegate new];
 UNUserNotificationCenter *u=UNUserNotificationCenter.currentNotificationCenter;
 u.delegate=delegate;
 [u requestAuthorizationWithOptions:UNAuthorizationOptionAlert|UNAuthorizationOptionSound completionHandler:^(BOOL ok,NSError *__unused e){atomic_store(&ready,ok);}];
 }
 }
}
void lw_pump(void){@autoreleasepool{[NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.1]];}}
int lw_notice(const char *key,const char *body){
 @autoreleasepool{
 if(!atomic_load(&ready))return -1;
 UNMutableNotificationContent *c=[UNMutableNotificationContent new];
 c.title=@"法务工作台 · 硬期限提醒";c.body=[NSString stringWithUTF8String:body];c.sound=UNNotificationSound.defaultSound;
 UNNotificationRequest *r=[UNNotificationRequest requestWithIdentifier:[NSString stringWithUTF8String:key] content:c trigger:nil];
 dispatch_semaphore_t sem=dispatch_semaphore_create(0);
 __block int result=-1;
 [UNUserNotificationCenter.currentNotificationCenter addNotificationRequest:r withCompletionHandler:^(NSError *e){result=e?-1:0;dispatch_semaphore_signal(sem);}];
 if(dispatch_semaphore_wait(sem,dispatch_time(DISPATCH_TIME_NOW,3*NSEC_PER_SEC)))return -1;
 return result;
 }
}

// The probe creates a unique item, never reads or changes the live account.
int lw_probe_kek(void) {
 @autoreleasepool {
  unsigned char bytes[32];
  if(SecRandomCopyBytes(kSecRandomDefault,sizeof(bytes),bytes)!=errSecSuccess)return -1;
  NSData *value=[NSData dataWithBytes:bytes length:sizeof(bytes)];
  for(size_t i=0;i<sizeof(bytes);i++)((volatile unsigned char *)bytes)[i]=0;
  NSDictionary *lookup=@{(__bridge id)kSecClass:(__bridge id)kSecClassGenericPassword,
   (__bridge id)kSecAttrService:@"local.legal-workbench.v2.staging",
   (__bridge id)kSecAttrAccount:NSUUID.UUID.UUIDString};
  NSMutableDictionary *add=[lookup mutableCopy];
  add[(__bridge id)kSecValueData]=value;
  add[(__bridge id)kSecAttrAccessible]=(__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly;
  if(SecItemAdd((__bridge CFDictionaryRef)add,NULL)!=errSecSuccess)return -1;
  NSMutableDictionary *read=[lookup mutableCopy];
  read[(__bridge id)kSecReturnData]=@YES;
  CFTypeRef data=NULL;
  OSStatus status=SecItemCopyMatching((__bridge CFDictionaryRef)read,&data);
  NSData *actual=CFBridgingRelease(data);
  OSStatus deleted=SecItemDelete((__bridge CFDictionaryRef)lookup);
  return status==errSecSuccess && deleted==errSecSuccess && [value isEqualToData:actual]?0:-1;
 }
}
