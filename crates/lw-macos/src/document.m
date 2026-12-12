#import <AppKit/AppKit.h>
#import <PDFKit/PDFKit.h>
#import <Vision/Vision.h>
#import <CoreML/CoreML.h>
#import <LocalAuthentication/LocalAuthentication.h>
#import <ImageIO/ImageIO.h>

void lw_release(void *p) { free(p); }

static int evaluate(LAContext *ctx,LAPolicy policy,NSString *prompt) {
    dispatch_semaphore_t done=dispatch_semaphore_create(0);
    __block int result=0;
    [ctx evaluatePolicy:policy localizedReason:prompt reply:^(BOOL ok,NSError *err){
        if(ok) result=1;
        else if(err.code==LAErrorUserFallback) result=2;
        else if(err.code==LAErrorUserCancel||err.code==LAErrorAppCancel||err.code==LAErrorSystemCancel) result=-1;
        dispatch_semaphore_signal(done);
    }];
    if(dispatch_semaphore_wait(done,dispatch_time(DISPATCH_TIME_NOW,90*NSEC_PER_SEC))){
        [ctx invalidate];return -1;
    }
    return result;
}
int lw_authorize(const char *reason) {
    @autoreleasepool {
        NSString *prompt=[NSString stringWithUTF8String:reason];
        LAContext *ctx=[LAContext new];
        ctx.touchIDAuthenticationAllowableReuseDuration=0;
        BOOL bio=[ctx canEvaluatePolicy:LAPolicyDeviceOwnerAuthenticationWithBiometrics error:nil];
        if(bio){
            int result=evaluate(ctx,LAPolicyDeviceOwnerAuthenticationWithBiometrics,prompt);
            if(result!=2) return result;
        }
        ctx=[LAContext new];
        if(![ctx canEvaluatePolicy:LAPolicyDeviceOwnerAuthentication error:nil])return 0;
        int result=evaluate(ctx,LAPolicyDeviceOwnerAuthentication,prompt);
        // Owner authentication does not disclose the credential selected.
        return result==1?3:MIN(0,result);
    }
}

static char *json(id value) {
    NSData *data=[NSJSONSerialization dataWithJSONObject:value options:NSJSONWritingFragmentsAllowed error:nil];
    if(!data)return NULL;
    return strdup([[[NSString alloc]initWithData:data encoding:NSUTF8StringEncoding] UTF8String]);
}
static NSDictionary *rect(CGRect a) {
    CGRect b=CGRectIntersection(CGRectMake(0,0,1,1),a);
    if(CGRectIsEmpty(b))return nil;
    return @{@"x":@(b.origin.x),@"y":@(1-CGRectGetMaxY(b)),@"w":@(b.size.width),@"h":@(b.size.height)};
}
static NSBitmapImageRep *raster(PDFPage *page,CGFloat w,CGFloat h,int limit) {
    double scale=limit/MAX(w,h);
    NSInteger x=MAX(1,round(w*scale)), y=MAX(1,round(h*scale));
    NSBitmapImageRep *img=[[NSBitmapImageRep alloc]initWithBitmapDataPlanes:NULL pixelsWide:x pixelsHigh:y bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:32];
    if(!img)return nil;
    CGContextRef ctx=[NSGraphicsContext graphicsContextWithBitmapImageRep:img].CGContext;
    CGRect dst=CGRectMake(0,0,x,y);
    CGContextSetRGBFillColor(ctx,1,1,1,1);
    CGContextFillRect(ctx,dst);
    if(page){
        CGContextConcatCTM(ctx,CGPDFPageGetDrawingTransform(page.pageRef,kCGPDFCropBox,dst,0,false));
        CGContextDrawPDFPage(ctx,page.pageRef);
    }
    return img;
}
static NSBitmapImageRep *photo(NSData *bytes,int limit) {
    CGImageSourceRef source=CGImageSourceCreateWithData((__bridge CFDataRef)bytes,NULL);
    if(!source)return nil;
    NSDictionary *opt=@{(__bridge id)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
        (__bridge id)kCGImageSourceCreateThumbnailWithTransform:@YES,(__bridge id)kCGImageSourceThumbnailMaxPixelSize:@(limit)};
    CGImageRef image=CGImageSourceCreateThumbnailAtIndex(source,0,(__bridge CFDictionaryRef)opt);
    CFRelease(source);
    if(!image)return nil;
    NSBitmapImageRep *rep=[[NSBitmapImageRep alloc]initWithCGImage:image];
    CGImageRelease(image);return rep;
}

char *lw_read_document(const unsigned char *p,size_t n,bool pdf,int index) {
 @autoreleasepool { @try {
    NSData *bytes=[NSData dataWithBytes:p length:n];
    PDFDocument *doc=pdf?[[PDFDocument alloc]initWithData:bytes]:nil;
    if(pdf && (doc.isEncrypted || doc.isLocked))return strdup("encrypted");
    NSInteger count=pdf?doc.pageCount:1;
    if(!count || index>=count)return NULL;
    if(count>200)return strdup("limit");
    NSMutableArray *pages=[NSMutableArray array];
    NSUInteger total=0,segments=0;
    for(NSInteger i=MAX(index,0);i<count;i++) @autoreleasepool {
        PDFPage *page=[doc pageAtIndex:i];
        if(pdf && !page.pageRef)return NULL;
        CGRect box=[page boundsForBox:kPDFDisplayBoxCropBox];
        CGFloat w=box.size.width,h=box.size.height;
        if(page.rotation%180){CGFloat t=w;w=h;h=t;}
        int cap=index<0?2200:1280;
        NSBitmapImageRep *img=nil;
        if(!pdf){
            img=photo(bytes,cap);
            if(!img)return NULL;
            w=img.pixelsWide;h=img.pixelsHigh;
        }
        if(!(w>0 && h>0 && w<=50000 && h<=50000))return strdup("limit");
        if(index>=0){
            while(cap>=320){
                if(pdf)img=raster(page,w,h,cap);
                NSData *png=[img representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
                if(!png)return NULL;
                if(png.length<=1200000)return json([png base64EncodedStringWithOptions:0]);
                cap/=2;
                if(!pdf)img=photo(bytes,cap);
            }
            return strdup("limit");
        }
        NSMutableArray *lines=[NSMutableArray array];
        if(page.numberOfCharacters>4194304)return strdup("limit");
        NSString *str=page.string;
        if([str lengthOfBytesUsingEncoding:NSUTF8StringEncoding]>4194304)return strdup("limit");
        if([[str stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] length]>=MAX(4,w*h/150000.0)){
            CGAffineTransform transform=CGPDFPageGetDrawingTransform(page.pageRef,kCGPDFCropBox,CGRectMake(0,0,1,1),0,false);
            for(NSUInteger j=0;j<str.length;){
                NSRange r=[str lineRangeForRange:NSMakeRange(j,0)];
                if(NSMaxRange(r)<=j)return NULL;
                j=NSMaxRange(r);
                NSString *text=[[str substringWithRange:r] stringByTrimmingCharactersInSet:NSCharacterSet.newlineCharacterSet];
                if(!text.length)continue;
                PDFSelection *selection=[page selectionForRange:NSMakeRange(r.location,text.length)];
                NSDictionary *b=rect(CGRectApplyAffineTransform([selection boundsForPage:page],transform));
                if(!b){[lines removeAllObjects];break;}
                [lines addObject:@{@"text":text,@"bboxes":@[b]}];
                if(++segments>25000)return strdup("limit");
            }
        }
        BOOL ocr=!lines.count;
        float score=1;
        if(ocr){
            if(pdf)img=raster(page,w,h,cap);
            if(!img.CGImage)return NULL;
            // Revision 3 can fail with CRImageReaderError 1 on subsequent
            // pages on this M1. Pin the repeatable bilingual accurate model.
            VNRecognizeTextRequest *request=nil;
            // A uniformly white scan has no observations. Some Vision revisions return an error.
            uint8_t samples[256*256];
            CGColorSpaceRef gray=CGColorSpaceCreateDeviceGray();
            CGContextRef check=CGBitmapContextCreate(samples,256,256,8,256,gray,(CGBitmapInfo)kCGImageAlphaNone);
            CGColorSpaceRelease(gray);
            if(!check)return NULL;
            memset(samples,255,sizeof(samples));
            CGContextDrawImage(check,CGRectMake(0,0,256,256),img.CGImage);
            CGContextRelease(check);
            BOOL blank=YES;
            for(int j=0;j<256*256;j++)if(samples[j]<250){blank=NO;break;}
            // Only the local recognition pass may be retried. Rebuild both
            // objects with the identical pixels and languages on a device error.
            for(int attempt=0;!blank && attempt<2;attempt++){
                request=[VNRecognizeTextRequest new];
                request.revision=VNRecognizeTextRequestRevision2;
                request.recognitionLevel=VNRequestTextRecognitionLevelAccurate;
                request.recognitionLanguages=@[@"zh-Hans",@"zh-Hant",@"en-US"];
                request.usesLanguageCorrection=YES;
                if(attempt==0){
                    if(@available(macOS 14.0,*)){
                        NSDictionary *devices=[request supportedComputeStageDevicesAndReturnError:nil];
                        for(VNComputeStage stage in devices)for(id device in devices[stage]){
                            if([device isKindOfClass:MLCPUComputeDevice.class]){
                                [request setComputeDevice:device forComputeStage:stage];
                                break;
                            }
                        }
                    }else request.usesCPUOnly=YES;
                }
                VNImageRequestHandler *handler=[[VNImageRequestHandler alloc]initWithCGImage:img.CGImage options:@{}];
                if([handler performRequests:@[request] error:nil])break;
                if(attempt==1)return NULL;
            }
            score=0;
            for(VNRecognizedTextObservation *ob in (blank?@[]:request.results)){
                VNRecognizedText *candidate=[ob topCandidates:1].firstObject;
                NSDictionary *b=rect(ob.boundingBox);
                if(!b || !candidate.string.length)continue;
                score+=candidate.confidence;
                [lines addObject:@{@"text":candidate.string,@"bboxes":@[b]}];
                if(++segments>25000)return strdup("limit");
            }
            score/=MAX(1,lines.count);
        }
        for(NSDictionary *line in lines)total+=[line[@"text"] lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
        if(total>4194304)return strdup("limit");
        [pages addObject:@{@"width":@(w),@"height":@(h),@"lines":lines,@"confidence":@(score),
            @"low_confidence":@((BOOL)(score<0.65||!lines.count)),@"extraction_kind":ocr?@"vision_ocr":@"pdf_text"}];
    }
    return json(pages);
 } @catch(NSException *e){return NULL;} }
}

// Synthetic material only. No files, fonts or images supplied by the caller.
void *lw_synthetic(int kind,size_t *n) {
 @autoreleasepool {
    CGRect box=CGRectMake(0,0,1200,480);
    NSMutableData *buf=[NSMutableData data];
    CGDataConsumerRef consumer=CGDataConsumerCreateWithCFData((__bridge CFMutableDataRef)buf);
    CGContextRef c=CGPDFContextCreate(consumer,&box,NULL);
    CGDataConsumerRelease(consumer);
    CGPDFContextBeginPage(c,NULL);
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext=[NSGraphicsContext graphicsContextWithCGContext:c flipped:NO];
    [@"合作协议 责任上限" drawAtPoint:NSMakePoint(90,240) withAttributes:@{NSFontAttributeName:[NSFont fontWithName:@"PingFangSC-Medium" size:88],NSForegroundColorAttributeName:NSColor.blackColor}];
    [NSGraphicsContext restoreGraphicsState];
    CGPDFContextEndPage(c);
    if(kind==4)for(int i=0;i<200;i++){
        CGPDFContextBeginPage(c,NULL);CGPDFContextEndPage(c);
    }
    CGPDFContextClose(c);CGContextRelease(c);
    NSData *out=buf;
    PDFDocument *doc=[[PDFDocument alloc]initWithData:out];
    if(kind==3)out=[doc dataRepresentationWithOptions:@{PDFDocumentOwnerPasswordOption:@"sample",PDFDocumentUserPasswordOption:@"locked"}];
    else if(kind==1||kind==2)out=[raster(kind==2?nil:[doc pageAtIndex:0],1200,480,1200) representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    *n=out.length;void *data=malloc(*n);memcpy(data,out.bytes,*n);return data;
 }
}
