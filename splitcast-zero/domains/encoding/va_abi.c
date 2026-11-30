/* Header-checked libva and Linux UAPI marshaling. Rust owns the lease and
 * sequencing. Derived from the R2 direct VPP experiment; no encoder here. */
#define _GNU_SOURCE
#include "../capture/obs-native/transport.h"
#include <drm_fourcc.h>
#include <va/va.h>
#include <va/va_drmcommon.h>
#include <va/va_vpp.h>
#include <linux/dma-buf.h>
#include <linux/sync_file.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <stdio.h>
#include <string.h>

int zc_va_vpp_config(VADisplay d, uint32_t w, uint32_t h, VAConfigID *c, VAContextID *v) {
    VAStatus r = vaCreateConfig(d, VAProfileNone, VAEntrypointVideoProc, NULL, 0, c);
    if (r != VA_STATUS_SUCCESS) return r;
    r = vaCreateContext(d, *c, (int)w, (int)h, VA_PROGRESSIVE, NULL, 0, v);
    if (r != VA_STATUS_SUCCESS) (void)vaDestroyConfig(d, *c);
    return r;
}
static void close_export(VADRMPRIMESurfaceDescriptor *e) {
    for (uint32_t i=0; i<e->num_objects && i<4; ++i)
        if (e->objects[i].fd>=0) close(e->objects[i].fd);
}
int zc_va_nv12(VADisplay d, uint32_t w, uint32_t h, VASurfaceID *id, int *fd, uint32_t *bytes) {
    VASurfaceAttrib attr={0};
    attr.type=VASurfaceAttribPixelFormat;
    attr.flags=VA_SURFACE_ATTRIB_SETTABLE;
    attr.value.type=VAGenericValueTypeInteger;
    attr.value.value.i=VA_FOURCC_NV12;
    VAStatus r=vaCreateSurfaces(d,VA_RT_FORMAT_YUV420,w,h,id,1,&attr,1);
    if(r!=VA_STATUS_SUCCESS)return r;
    VADRMPRIMESurfaceDescriptor e={0};
    r=vaExportSurfaceHandle(d,*id,VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
        VA_EXPORT_SURFACE_READ_ONLY|VA_EXPORT_SURFACE_COMPOSED_LAYERS,&e);
    if(r==VA_STATUS_SUCCESS) {
        if(e.num_objects==1 && e.objects[0].fd>=0 && e.objects[0].size>0 && e.width==w && e.height==h &&
           e.num_layers==1 && e.layers[0].drm_format==DRM_FORMAT_NV12 &&
           e.layers[0].num_planes==2 && e.layers[0].object_index[0]==0 &&
           e.layers[0].object_index[1]==0) {
            *fd=e.objects[0].fd;
            *bytes=e.objects[0].size;
            return 0;
        }
        close_export(&e);
        r=VA_STATUS_ERROR_UNSUPPORTED_RT_FORMAT;
    }
    (void)vaDestroySurfaces(d,id,1);
    return r;
}
int zc_va_import_rgb(VADisplay d,const struct zc_frame *f,int fd,VASurfaceID *id) {
    off_t size=lseek(fd,0,SEEK_END);
    if(size<=0 || (uint64_t)size>UINT32_MAX)return VA_STATUS_ERROR_INVALID_PARAMETER;
    VADRMPRIMESurfaceDescriptor p={0};
    p.fourcc=VA_FOURCC_BGRX;p.width=f->width;p.height=f->height;p.num_objects=1;
    p.objects[0].fd=fd;p.objects[0].size=(uint32_t)size;p.objects[0].drm_format_modifier=f->modifier;
    p.num_layers=1;p.layers[0].drm_format=f->format;p.layers[0].num_planes=1;
    p.layers[0].offset[0]=f->offset;p.layers[0].pitch[0]=f->stride;
    VASurfaceAttrib a[2]={0};
    a[0].type=VASurfaceAttribMemoryType;a[0].flags=VA_SURFACE_ATTRIB_SETTABLE;
    a[0].value.type=VAGenericValueTypeInteger;a[0].value.value.i=VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2;
    a[1].type=VASurfaceAttribExternalBufferDescriptor;a[1].flags=VA_SURFACE_ATTRIB_SETTABLE;
    a[1].value.type=VAGenericValueTypePointer;a[1].value.value.p=&p;
    VAStatus r=vaCreateSurfaces(d,VA_RT_FORMAT_RGB32,f->width,f->height,id,1,a,2);
    if(r!=VA_STATUS_SUCCESS)return r;
    VADRMPRIMESurfaceDescriptor e={0};
    r=vaExportSurfaceHandle(d,*id,VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
        VA_EXPORT_SURFACE_READ_ONLY|VA_EXPORT_SURFACE_COMPOSED_LAYERS,&e);
    if(r==VA_STATUS_SUCCESS) {
        struct stat st;
        int same=e.num_objects==1 && e.objects[0].fd>=0 &&
            fstat(e.objects[0].fd,&st)==0 && (uint64_t)st.st_dev==f->device &&
            (uint64_t)st.st_ino==f->inode && e.objects[0].drm_format_modifier==f->modifier &&
            e.width==f->width && e.height==f->height && e.num_layers==1 &&
            e.layers[0].drm_format==f->format && e.layers[0].num_planes==1 &&
            e.layers[0].object_index[0]==0 && e.layers[0].pitch[0]==f->stride &&
            e.layers[0].offset[0]==f->offset;
        close_export(&e);
        if(same)return 0;
        r=VA_STATUS_ERROR_INVALID_PARAMETER;
    }
    (void)vaDestroySurfaces(d,id,1);
    return r;
}
int zc_va_submit_vpp(VADisplay d,VAContextID v,VASurfaceID rgb,VASurfaceID dst,
                    uint16_t width,uint16_t height,VABufferID *buffer) {
    VARectangle crop={0,0,width,height};
    VAProcPipelineParameterBuffer p={0};
    p.surface=rgb;p.surface_region=&crop;p.output_region=&crop;
    p.surface_color_standard=VAProcColorStandardBT709;
    p.output_color_standard=VAProcColorStandardBT709;
    p.input_color_properties.color_range=VA_SOURCE_RANGE_FULL;
    p.output_color_properties.color_range=VA_SOURCE_RANGE_REDUCED;
    p.output_background_color=0xff000000;
    VAStatus r=vaCreateBuffer(d,v,VAProcPipelineParameterBufferType,sizeof p,1,&p,buffer);
    if(r==VA_STATUS_SUCCESS)r=vaBeginPicture(d,v,dst);
    if(r==VA_STATUS_SUCCESS)r=vaRenderPicture(d,v,buffer,1);
    if(r==VA_STATUS_SUCCESS)r=vaEndPicture(d,v);
    return r;
}
/* Snapshot the output's writers, not unrelated readers of the source. */
int zc_va_writer_fence(int fd) {
    struct dma_buf_export_sync_file req={.flags=DMA_BUF_SYNC_READ,.fd=-1};
    return ioctl(fd,DMA_BUF_IOCTL_EXPORT_SYNC_FILE,&req)==0 ? req.fd : -1;
}
int zc_va_fence_status(int fd) {
    struct sync_file_info info={0};
    if(ioctl(fd,SYNC_IOC_FILE_INFO,&info)!=0 || !info.num_fences)return -1;
    return info.status;
}
