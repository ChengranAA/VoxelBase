#include <float.h>
#include <stdio.h>
#include <strings.h>
#include <zlib.h>
#include "load/progressive_loader_internal.h"

#define NBINS 4096
#define PROGRESSIVE_THRESHOLD_BYTES (512ULL * 1024ULL * 1024ULL)

int voxelbase_is_gz_path(const char *path) {
    size_t len = path ? strlen(path) : 0;
    return len >= 3 && strcasecmp(path + len - 3, ".gz") == 0;
}

size_t voxelbase_raw_data_bytes(const nifti_image *nim) {
    if (!nim || nim->nvox <= 0 || nim->nbyper <= 0) return 0;
    return (size_t)nim->nvox * (size_t)nim->nbyper;
}

static int is_nii_gz_path(const char *path) {
    size_t len = path ? strlen(path) : 0;
    return len >= 7 && strcasecmp(path + len - 7, ".nii.gz") == 0;
}

int voxelbase_should_progressive_load(const nifti_image *nim, const char *path) {
    if (!nim || nim->nt <= 1) return 0;
    if (voxelbase_is_gz_path(path) && !is_nii_gz_path(path)) return 0;
    return voxelbase_raw_data_bytes(nim) >= PROGRESSIVE_THRESHOLD_BYTES;
}

int voxelbase_progressive_uses_persistent_cache(const char *path) {
    (void)path;
    return 0;
}

float *loader_convert_volume_float32(nifti_image *nim, ImageSlot *slot) {
    int64_t nvox_total = nim->nvox;
    int64_t nvox_t0 = (int64_t)slot->nx * slot->ny * slot->nz;
    int src_dtype = nim->datatype;
    double slope = nim->scl_slope;
    double inter = nim->scl_inter;
    float *dst = (float *)malloc((size_t)nvox_total * sizeof(float));
    if (!dst) return NULL;

    double lo = DBL_MAX, hi = -DBL_MAX;
    if (src_dtype == NIFTI_TYPE_INT16 && slope == 1.0 && inter == 0.0) {
        const short *s = (const short *)nim->data;
        for (int64_t i = 0; i < nvox_total; i++) {
            float v = (float)s[i];
            dst[i] = v;
            if (i < nvox_t0) {
                if (v < lo) lo = v;
                if (v > hi) hi = v;
            }
        }
    } else if (src_dtype == NIFTI_TYPE_INT16) {
        const short *s = (const short *)nim->data;
        for (int64_t i = 0; i < nvox_total; i++) {
            float v = (float)((double)s[i] * slope + inter);
            dst[i] = v;
            if (i < nvox_t0) {
                if (v < lo) lo = v;
                if (v > hi) hi = v;
            }
        }
    } else if (src_dtype == NIFTI_TYPE_UINT8 && slope == 1.0 && inter == 0.0) {
        const unsigned char *s = (const unsigned char *)nim->data;
        for (int64_t i = 0; i < nvox_total; i++) {
            float v = (float)s[i];
            dst[i] = v;
            if (i < nvox_t0) {
                if (v < lo) lo = v;
                if (v > hi) hi = v;
            }
        }
    } else if (src_dtype == NIFTI_TYPE_FLOAT32 && slope == 1.0 && inter == 0.0) {
        memcpy(dst, nim->data, (size_t)nvox_total * sizeof(float));
        for (int64_t i = 0; i < nvox_t0; i++) {
            float v = dst[i];
            if (v < lo) lo = v;
            if (v > hi) hi = v;
        }
    } else if (src_dtype == NIFTI_TYPE_FLOAT32) {
        const float *s = (const float *)nim->data;
        for (int64_t i = 0; i < nvox_total; i++) {
            float v = (float)((double)s[i] * slope + inter);
            dst[i] = v;
            if (i < nvox_t0) {
                if (v < lo) lo = v;
                if (v > hi) hi = v;
            }
        }
    } else {
        for (int64_t i = 0; i < nvox_total; i++) {
            int64_t nvox_per_vol = (int64_t)slot->nx * slot->ny * slot->nz;
            int64_t r = nvox_per_vol > 0 ? i % nvox_per_vol : i;
            int64_t t = nvox_per_vol > 0 ? i / nvox_per_vol : 0;
            float v = (float)nifti_image_get_voxel(nim, r % slot->nx,
                (r / slot->nx) % slot->ny,
                (r / ((int64_t)slot->nx * slot->ny)) % slot->nz, t);
            dst[i] = v;
            if (i < nvox_t0) {
                if (v < lo) lo = v;
                if (v > hi) hi = v;
            }
        }
    }

    if (nvox_t0 >= 4096 && lo < hi) {
        int hist[NBINS];
        memset(hist, 0, sizeof(hist));
        double range = hi - lo;
        for (int64_t i = 0; i < nvox_t0; i++) {
            int b = (int)(((double)dst[i] - lo) / range * (NBINS - 1));
            if (b < 0) b = 0;
            if (b >= NBINS) b = NBINS - 1;
            hist[b]++;
        }
        int64_t p2 = nvox_t0 * 2 / 100, p98 = nvox_t0 * 98 / 100, sum = 0;
        int lo_bin = 0, hi_bin = NBINS - 1;
        for (int b = 0; b < NBINS; b++) {
            sum += hist[b];
            if (sum < p2) lo_bin = b + 1;
            if (sum < p98) hi_bin = b;
        }
        if (lo_bin >= hi_bin) hi_bin = lo_bin + 1;
        slot->vmin = lo + range * lo_bin / NBINS;
        slot->vmax = lo + range * hi_bin / NBINS;
    } else if (lo < hi) {
        slot->vmin = lo;
        slot->vmax = hi;
    } else {
        slot->vmin = 0.0;
        slot->vmax = 1.0;
    }
    slot->auto_vmin = slot->vmin;
    slot->auto_vmax = slot->vmax;
    return dst;
}

void loader_init_slot_metadata(ImageSlot *slot, nifti_image *nim, const char *path) {
    slot->nim = nim;
    slot->nx = (int)nim->nx;
    slot->ny = (int)nim->ny;
    slot->nz = (int)nim->nz;
    slot->nt = (int)nim->nt;
    slot->dx = nim->dx;
    slot->dy = nim->dy;
    slot->dz = nim->dz;
    slot->tr = nim->dt;
    slot->cmap = 0;
    slot->ct = 0;
    slot->zoom = 1.0;
    slot->zoom_sync = 0;
    slot->cx = slot->nx / 2;
    slot->cy = slot->ny / 2;
    slot->cz = slot->nz / 2;
    slot->cross_sync = 1;
    slot->loaded_t_count = slot->nt > 0 ? slot->nt : 1;
    slot->full_ready = 1;
    snprintf(slot->source_path, sizeof(slot->source_path), "%s", path ? path : "");
    const char *fn = path ? strrchr(path, '/') : NULL;
    fn = fn ? fn + 1 : (path ? path : "[image]");
    snprintf(slot->filename, sizeof(slot->filename), "%s", fn);
}

static int read_first_volume_raw(nifti_image *nim, void **raw_out) {
    if (!nim || !nim->iname || nim->nx <= 0 || nim->ny <= 0 || nim->nz <= 0 || nim->nbyper <= 0)
        return -1;
    size_t n3 = (size_t)nim->nx * (size_t)nim->ny * (size_t)nim->nz;
    size_t bytes = n3 * (size_t)nim->nbyper;
    void *raw = malloc(bytes);
    if (!raw) return -1;
    if (voxelbase_is_gz_path(nim->iname)) {
        gzFile gz = gzopen(nim->iname, "rb");
        if (!gz) {
            free(raw);
            return -1;
        }
        unsigned char discard[65536];
        long long remaining_skip = nim->iname_offset;
        while (remaining_skip > 0) {
            unsigned chunk = (unsigned)(remaining_skip > (long long)sizeof(discard) ? sizeof(discard) : remaining_skip);
            int got = gzread(gz, discard, chunk);
            if (got <= 0) {
                gzclose(gz);
                free(raw);
                return -1;
            }
            remaining_skip -= got;
        }
        size_t done = 0;
        while (done < bytes) {
            unsigned chunk = (unsigned)((bytes - done) > 0x40000000u ? 0x40000000u : (bytes - done));
            int got = gzread(gz, (unsigned char *)raw + done, chunk);
            if (got <= 0) {
                gzclose(gz);
                free(raw);
                return -1;
            }
            done += (size_t)got;
        }
        gzclose(gz);
    } else {
        FILE *fp = fopen(nim->iname, "rb");
        if (!fp) {
            free(raw);
            return -1;
        }
        if (fseeko(fp, (off_t)nim->iname_offset, SEEK_SET) != 0) {
            fclose(fp);
            free(raw);
            return -1;
        }
        size_t got = fread(raw, 1, bytes, fp);
        fclose(fp);
        if (got != bytes) {
            free(raw);
            return -1;
        }
    }
    if (nim->byteorder != nifti_short_order() && nim->swapsize > 0)
        nifti_swap_Nbytes(n3, nim->swapsize, raw);
    *raw_out = raw;
    return 0;
}

static float *convert_first_volume_float32(nifti_image *nim, ImageSlot *slot) {
    void *raw = NULL;
    if (read_first_volume_raw(nim, &raw) != 0) return NULL;
    nifti_image view = *nim;
    view.nt = 1;
    view.nvox = (int64_t)slot->nx * slot->ny * slot->nz;
    view.data = raw;
    float *vol = loader_convert_volume_float32(&view, slot);
    free(raw);
    return vol;
}

static void *progressive_worker_main(void *arg) {
    ProgressiveJob *job = (ProgressiveJob *)arg;
    float *vol = NULL;
    int success = 0;
    char err[128] = "background load failed";
    nifti_image *nim = nifti_image_load(job->path, 1);
    if (!nim || !nim->data) {
        snprintf(err, sizeof(err), "background full load failed");
    } else {
        ImageSlot tmp;
        memset(&tmp, 0, sizeof(tmp));
        loader_init_slot_metadata(&tmp, nim, job->path);
        vol = loader_convert_volume_float32(nim, &tmp);
        if (vol) success = 1;
        else snprintf(err, sizeof(err), "background conversion failed");
    }
    pthread_mutex_lock(&job->mutex);
    job->success = success;
    if (success) {
        job->full_nim = nim;
        job->full_vol = vol;
    } else {
        if (nim) nifti_image_free(nim);
        free(vol);
        snprintf(job->error, sizeof(job->error), "%s", err);
    }
    job->completed = 1;
    pthread_mutex_unlock(&job->mutex);
    return NULL;
}

static int start_progressive_worker(ImageSlot *slot, const char *path) {
    ProgressiveJob *job = (ProgressiveJob *)calloc(1, sizeof(*job));
    if (!job) return -1;
    pthread_mutex_init(&job->mutex, NULL);
    snprintf(job->path, sizeof(job->path), "%s", path);
    if (pthread_create(&job->thread, NULL, progressive_worker_main, job) != 0) {
        pthread_mutex_destroy(&job->mutex);
        free(job);
        return -1;
    }
    slot->progressive_job = job;
    slot->progressive = 1;
    slot->loading = 1;
    slot->full_ready = 0;
    slot->load_failed = 0;
    slot->loaded_t_count = 1;
    snprintf(slot->load_status, sizeof(slot->load_status), "loading full 4D in background");
    return 0;
}

int progressive_load_slot(ImageSlot *slot, const char *path) {
    nifti_image *nim = nifti_image_load(path, 0);
    if (!nim) return -1;
    loader_init_slot_metadata(slot, nim, path);
    slot->vol = convert_first_volume_float32(nim, slot);
    if (!slot->vol) {
        nifti_image_free(nim);
        return -1;
    }
    if (start_progressive_worker(slot, path) != 0) {
        slot->progressive = 1;
        slot->loading = 0;
        slot->full_ready = 0;
        slot->load_failed = 1;
        slot->loaded_t_count = 1;
        snprintf(slot->load_status, sizeof(slot->load_status), "background load start failed");
    }
    return 0;
}

void progressive_poll(App *app) {
    if (!app) return;
    for (int i = 0; i < app->num_slots; i++) {
        ImageSlot *slot = &app->slots[i];
        ProgressiveJob *job = slot->progressive_job;
        if (!job) continue;
        pthread_mutex_lock(&job->mutex);
        int completed = job->completed;
        int success = job->success;
        pthread_mutex_unlock(&job->mutex);
        if (!completed) continue;
        pthread_join(job->thread, NULL);
        if (success) {
            nifti_image_free(slot->nim);
            free(slot->vol);
            free(slot->ts_data);
            slot->ts_data = NULL;
            slot->ts_valid = 0;
            slot->nim = job->full_nim;
            slot->vol = job->full_vol;
            slot->loaded_t_count = slot->nt > 0 ? slot->nt : 1;
            slot->loading = 0;
            slot->full_ready = 1;
            slot->load_failed = 0;
            snprintf(slot->load_status, sizeof(slot->load_status), "full 4D ready");
            if (slot->ct >= slot->nt) slot->ct = 0;
            app->dirty_slices = 1;
            app->dirty_contrast = 1;
            app->force_texture_recreate = 1;
        } else {
            slot->loading = 0;
            slot->full_ready = 0;
            slot->load_failed = 1;
            slot->loaded_t_count = 1;
            slot->ct = 0;
            snprintf(slot->load_status, sizeof(slot->load_status), "%s", job->error[0] ? job->error : "background load failed");
            app->dirty_slices = 1;
        }
        pthread_mutex_destroy(&job->mutex);
        free(job);
        slot->progressive_job = NULL;
    }
}

void progressive_cleanup_slot(ImageSlot *slot) {
    if (!slot || !slot->progressive_job) return;
    ProgressiveJob *job = slot->progressive_job;
    pthread_join(job->thread, NULL);
    if (job->full_nim) nifti_image_free(job->full_nim);
    free(job->full_vol);
    pthread_mutex_destroy(&job->mutex);
    free(job);
    slot->progressive_job = NULL;
}
