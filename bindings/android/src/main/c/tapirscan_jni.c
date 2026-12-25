/* JNI bridge from org.tapirscan.android.Scanner and Content to the Tapirscan C library. */
#include <jni.h>
#include <stdlib.h>
#include <string.h>
#include <tapirscan.h>

/* Text crosses as UTF-8 byte[]: JNI's NewStringUTF expects modified UTF-8. */
static jbyteArray utf8_bytes(JNIEnv *env, const char *text, size_t length) {
    jbyteArray bytes = (*env)->NewByteArray(env, (jsize)length);
    if (bytes) (*env)->SetByteArrayRegion(env, bytes, 0, (jsize)length, (const jbyte *)text);
    return bytes;
}

static void throw_error(JNIEnv *env, int32_t status, const char *message) {
    if ((*env)->ExceptionCheck(env)) return;
    const char *text = message && *message ? message : tapirscan_status_message(status);
    jclass type = (*env)->FindClass(env, "org/tapirscan/android/ScannerException");
    if (!type) return;
    jmethodID init = (*env)->GetMethodID(env, type, "<init>", "(I[B)V");
    if (!init) return;
    jbyteArray bytes = utf8_bytes(env, text, strlen(text));
    if (!bytes) return;
    jobject error = (*env)->NewObject(env, type, init, (jint)status, bytes);
    if (error) (*env)->Throw(env, (jthrowable)error);
}

/* Store a value in an array slot and release its local reference; false for NULL. */
static int store(JNIEnv *env, jobjectArray array, jsize index, jobject value) {
    if (!value) return 0;
    (*env)->SetObjectArrayElement(env, array, index, value);
    (*env)->DeleteLocalRef(env, value);
    return 1;
}

/* tapirscan_result_copy or tapirscan_content_copy. */
typedef int32_t (*copy_function)(uint64_t handle, uint64_t index, uint32_t part, uint8_t *out,
                                 uint64_t capacity);

/* Copy one variable-length barcode field or content part as UTF-8 bytes. NULL without an
   exception when the field is absent; NULL with a pending exception on failure. */
static jbyteArray copy_bytes(JNIEnv *env, copy_function copy, uint64_t handle, uint64_t index,
                             uint32_t part, uint64_t length) {
    if (length == TAPIRSCAN_ABSENT) return NULL;
    char *buffer = malloc(length + 1);
    int32_t status = buffer ? copy(handle, index, part, (uint8_t *)buffer, length + 1)
                            : TAPIRSCAN_INTERNAL_ERROR;
    jbyteArray bytes = status == TAPIRSCAN_OK ? utf8_bytes(env, buffer, length) : NULL;
    free(buffer);
    if (status != TAPIRSCAN_OK) throw_error(env, status, NULL);
    return bytes;
}

JNIEXPORT jlong JNICALL Java_org_tapirscan_android_Scanner_nativeCreate(
    JNIEnv *env, jclass type, jint mode, jlong formats, jint add_on_policy, jint parallel) {
    (void)type;
    tapirscan_scanner_options options = TAPIRSCAN_SCANNER_OPTIONS_INIT;
    options.mode = (uint32_t)mode;
    options.formats = (uint64_t)formats;
    options.ean_add_on_policy = (uint32_t)add_on_policy;
    options.parallel = (uint32_t)parallel;
    tapirscan_scanner scanner = 0;
    tapirscan_error error = {{0}};
    int32_t status = tapirscan_scanner_create(&options, &scanner, &error);
    if (status != TAPIRSCAN_OK) {
        throw_error(env, status, error.message);
        return 0;
    }
    return (jlong)scanner;
}

JNIEXPORT void JNICALL Java_org_tapirscan_android_Scanner_nativeDestroy(
    JNIEnv *env, jclass type, jlong handle) {
    (void)env;
    (void)type;
    tapirscan_scanner_destroy((tapirscan_scanner)handle);
}

/* One result entry as a Barcode, or NULL with a pending exception. */
static jobject barcode_object(JNIEnv *env, jclass type, jmethodID init, tapirscan_result result,
                              uint64_t index) {
    tapirscan_barcode barcode = {.struct_size = sizeof barcode};
    int32_t status = tapirscan_result_barcode(result, index, &barcode);
    if (status != TAPIRSCAN_OK) {
        throw_error(env, status, NULL);
        return NULL;
    }
    jdouble corners[8];
    for (int c = 0; c < 4; c++) {
        corners[2 * c] = barcode.polygon[c].x;
        corners[2 * c + 1] = barcode.polygon[c].y;
    }
    jobject value = NULL;
    jbyteArray payload = NULL, add_on = NULL, append_id = NULL, start_stop = NULL;
    jbyteArray identifier = NULL;
    jdoubleArray polygon = NULL;
    jbyteArray text =
        copy_bytes(env, tapirscan_result_copy, result, index, TAPIRSCAN_FIELD_TEXT, barcode.text_length);
    if (!text) goto cleanup;
    payload = copy_bytes(env, tapirscan_result_copy, result, index, TAPIRSCAN_FIELD_PAYLOAD_BYTES,
                         barcode.payload_bytes_length);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    add_on = copy_bytes(env, tapirscan_result_copy, result, index, TAPIRSCAN_FIELD_EAN_ADD_ON,
                        barcode.ean_add_on_length);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    append_id = copy_bytes(env, tapirscan_result_copy, result, index,
                           TAPIRSCAN_FIELD_STRUCTURED_APPEND_ID, barcode.structured_append_id_length);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    start_stop = copy_bytes(env, tapirscan_result_copy, result, index,
                            TAPIRSCAN_FIELD_CODABAR_START_STOP,
                            barcode.format == TAPIRSCAN_FORMAT_CODABAR ? 2 : TAPIRSCAN_ABSENT);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    /* Three characters, without a length field: a failed copy means none. */
    char code[4];
    if (tapirscan_result_copy(result, index, TAPIRSCAN_FIELD_SYMBOLOGY_IDENTIFIER, (uint8_t *)code,
                              sizeof code) == TAPIRSCAN_OK) {
        identifier = utf8_bytes(env, code, 3);
        if (!identifier) goto cleanup;
    }
    polygon = (*env)->NewDoubleArray(env, 8);
    if (!polygon) goto cleanup;
    (*env)->SetDoubleArrayRegion(env, polygon, 0, 8, corners);
    value = (*env)->NewObject(env, type, init, text, (jlong)barcode.format, polygon,
                              (jlong)barcode.support, payload, add_on,
                              (jboolean)(barcode.gs1 != 0),
                              (jboolean)(barcode.reader_initialization != 0),
                              (jlong)barcode.structured_append_index,
                              (jlong)barcode.structured_append_count, append_id,
                              (jint)barcode.structured_append_parity, start_stop,
                              (jlong)barcode.composite_linear_format,
                              (jlong)barcode.composite_linear_length, identifier);
cleanup:
    if (text) (*env)->DeleteLocalRef(env, text);
    if (payload) (*env)->DeleteLocalRef(env, payload);
    if (add_on) (*env)->DeleteLocalRef(env, add_on);
    if (append_id) (*env)->DeleteLocalRef(env, append_id);
    if (start_stop) (*env)->DeleteLocalRef(env, start_stop);
    if (identifier) (*env)->DeleteLocalRef(env, identifier);
    if (polygon) (*env)->DeleteLocalRef(env, polygon);
    return value;
}

/* Every result barcode as a Barcode[]; NULL with a pending exception on failure. */
static jobjectArray barcode_array(JNIEnv *env, tapirscan_result result) {
    uint64_t count = 0;
    int32_t status = tapirscan_result_count(result, &count);
    if (status != TAPIRSCAN_OK) {
        throw_error(env, status, NULL);
        return NULL;
    }
    jobjectArray out = NULL;
    jmethodID init = NULL;
    jclass type = (*env)->FindClass(env, "org/tapirscan/android/Barcode");
    if (!type) goto cleanup;
    init = (*env)->GetMethodID(env, type, "<init>", "([BJ[DJ[B[BZZJJ[BI[BJJ[B)V");
    if (!init) goto cleanup;
    out = (*env)->NewObjectArray(env, (jsize)count, type, NULL);
    for (uint64_t i = 0; out && i < count; i++)
        if (!store(env, out, (jsize)i, barcode_object(env, type, init, result, i))) break;
cleanup:
    if (type) (*env)->DeleteLocalRef(env, type);
    return (*env)->ExceptionCheck(env) ? NULL : out;
}

/* Undecoded regions as eight polygon coordinates and the format bit each; NULL with a pending
   exception on failure. */
static jdoubleArray region_array(JNIEnv *env, tapirscan_result result, uint64_t count) {
    jdoubleArray out = (*env)->NewDoubleArray(env, (jsize)(9 * count));
    for (uint64_t i = 0; out && i < count; i++) {
        tapirscan_region region = {.struct_size = sizeof region};
        int32_t status = tapirscan_result_undecoded(result, i, &region);
        if (status != TAPIRSCAN_OK) {
            (*env)->DeleteLocalRef(env, out);
            throw_error(env, status, NULL);
            return NULL;
        }
        jdouble values[9];
        for (int c = 0; c < 4; c++) {
            values[2 * c] = region.polygon[c].x;
            values[2 * c + 1] = region.polygon[c].y;
        }
        values[8] = (jdouble)region.format;
        (*env)->SetDoubleArrayRegion(env, out, (jsize)(9 * i), 9, values);
    }
    return out;
}

/* The inspection payload after the barcodes: regions, summary and diagnostics JSON. Stores them
   in out[1..3]; leaves a pending exception on failure. */
static void fill_inspection(JNIEnv *env, tapirscan_result result, jobjectArray out) {
    tapirscan_summary summary = {.struct_size = sizeof summary};
    jdoubleArray info = NULL;
    char *json = NULL;
    uint64_t length = 0;
    int32_t status = tapirscan_result_info(result, &summary);
    if (status != TAPIRSCAN_OK) goto cleanup;
    if (!store(env, out, 1, region_array(env, result, summary.undecoded_count))) goto cleanup;
    info = (*env)->NewDoubleArray(env, 4);
    if (!info) goto cleanup;
    (*env)->SetDoubleArrayRegion(env, info, 0, 4,
                                 (const jdouble[]){(jdouble)summary.width, (jdouble)summary.height,
                                                   (jdouble)summary.mode, summary.elapsed_ms});
    store(env, out, 2, info);
    status = tapirscan_result_json_length(result, &length);
    if (status != TAPIRSCAN_OK) goto cleanup;
    json = malloc(length + 1);
    if (!json) {
        status = TAPIRSCAN_INTERNAL_ERROR;
        goto cleanup;
    }
    status = tapirscan_result_copy_json(result, (uint8_t *)json, length + 1);
    if (status == TAPIRSCAN_OK) store(env, out, 3, utf8_bytes(env, json, length));
cleanup:
    free(json);
    if (status != TAPIRSCAN_OK) throw_error(env, status, NULL);
}

/* Scan or inspect and convert the result: {Barcode[]} or {Barcode[], double[], double[], byte[]};
   NULL with a pending exception on failure. */
static jobjectArray scan(JNIEnv *env, jlong handle, const uint8_t *data, uint64_t length,
                         jint width, jint height, jint channels, jint stride, jlong formats,
                         jboolean first, jboolean inspect) {
    if (width < 0 || height < 0 || channels < 0 || stride < 0) {
        throw_error(env, TAPIRSCAN_INVALID_ARGUMENT, "dimensions must not be negative");
        return NULL;
    }
    tapirscan_image image = {.struct_size = sizeof image,
                             .channels = (uint32_t)channels,
                             .length = length,
                             .width = (uint64_t)width,
                             .height = (uint64_t)height,
                             .stride = (uint64_t)stride,
                             .data = data};
    tapirscan_scan_options options = TAPIRSCAN_SCAN_OPTIONS_INIT;
    options.stop_after_first = first ? 1 : 0;
    options.formats = (uint64_t)formats;
    tapirscan_result result = 0;
    tapirscan_error error = {{0}};
    int32_t status = inspect
        ? tapirscan_inspect((tapirscan_scanner)handle, &image, &options, &result, &error)
        : tapirscan_scan((tapirscan_scanner)handle, &image, &options, &result, &error);
    if (status != TAPIRSCAN_OK) {
        throw_error(env, status, error.message);
        return NULL;
    }
    jobjectArray out = NULL;
    jclass object = (*env)->FindClass(env, "java/lang/Object");
    if (!object) goto cleanup;
    out = (*env)->NewObjectArray(env, inspect ? 4 : 1, object, NULL);
    if (!out || !store(env, out, 0, barcode_array(env, result))) goto cleanup;
    if (inspect) fill_inspection(env, result, out);
cleanup:
    tapirscan_result_destroy(result);
    if (object) (*env)->DeleteLocalRef(env, object);
    return (*env)->ExceptionCheck(env) ? NULL : out;
}

JNIEXPORT jobjectArray JNICALL Java_org_tapirscan_android_Scanner_nativeScanDirect(
    JNIEnv *env, jclass type, jlong handle, jobject buffer, jint offset, jint length, jint width,
    jint height, jint channels, jint stride, jlong formats, jboolean first, jboolean inspect) {
    (void)type;
    uint8_t *base = (*env)->GetDirectBufferAddress(env, buffer);
    if (!base || offset < 0 || length < 0) {
        throw_error(env, TAPIRSCAN_INVALID_ARGUMENT, "expected a direct buffer");
        return NULL;
    }
    return scan(env, handle, base + offset, (uint64_t)length, width, height, channels, stride,
                formats, first, inspect);
}

JNIEXPORT jobjectArray JNICALL Java_org_tapirscan_android_Scanner_nativeScanArray(
    JNIEnv *env, jclass type, jlong handle, jbyteArray pixels, jint width, jint height,
    jint channels, jint stride, jlong formats, jboolean first, jboolean inspect) {
    (void)type;
    jsize length = (*env)->GetArrayLength(env, pixels);
    jbyte *data = (*env)->GetByteArrayElements(env, pixels, NULL);
    if (!data) return NULL;
    jobjectArray out = scan(env, handle, (const uint8_t *)data, (uint64_t)length, width, height,
                            channels, stride, formats, first, inspect);
    (*env)->ReleaseByteArrayElements(env, pixels, data, JNI_ABORT);
    return out;
}

/* Parsed content as UTF-8 byte arrays: the kind name, then name and value of each field.
   NULL without an exception when the text has no recognized structure. A nonzero format
   is the read's format bit, which settles text that is ambiguous alone. */
JNIEXPORT jobjectArray JNICALL Java_org_tapirscan_android_Content_nativeParse(
    JNIEnv *env, jclass type, jlong format, jbyteArray text, jboolean gs1) {
    (void)type;
    jsize length = (*env)->GetArrayLength(env, text);
    jbyte *data = (*env)->GetByteArrayElements(env, text, NULL);
    if (!data) return NULL;
    tapirscan_content content = 0;
    tapirscan_error error = {{0}};
    int32_t status =
        format ? tapirscan_parse_barcode_content((uint64_t)format, (const uint8_t *)data,
                                                 (uint64_t)length, gs1 ? 1 : 0, &content, &error)
               : tapirscan_parse_content((const uint8_t *)data, (uint64_t)length, gs1 ? 1 : 0,
                                         &content, &error);
    (*env)->ReleaseByteArrayElements(env, text, data, JNI_ABORT);
    if (status != TAPIRSCAN_OK) {
        throw_error(env, status, error.message);
        return NULL;
    }
    if (content == 0) return NULL;
    jclass bytes_type = NULL;
    jobjectArray out = NULL;
    const char *kind = NULL;
    tapirscan_content_summary summary = {.struct_size = sizeof summary};
    status = tapirscan_content_info(content, &summary);
    if (status != TAPIRSCAN_OK) goto cleanup;
    kind = tapirscan_content_kind_name(summary.kind);
    if (!kind) {
        status = TAPIRSCAN_INTERNAL_ERROR;
        goto cleanup;
    }
    bytes_type = (*env)->FindClass(env, "[B");
    if (!bytes_type) goto cleanup;
    out = (*env)->NewObjectArray(env, (jsize)(1 + 2 * summary.field_count), bytes_type, NULL);
    if (!out || !store(env, out, 0, utf8_bytes(env, kind, strlen(kind)))) goto cleanup;
    for (uint64_t i = 0; i < summary.field_count; i++) {
        tapirscan_content_lengths lengths = {.struct_size = sizeof lengths};
        status = tapirscan_content_field(content, i, &lengths);
        if (status != TAPIRSCAN_OK) goto cleanup;
        jbyteArray name = copy_bytes(env, tapirscan_content_copy, content, i,
                                     TAPIRSCAN_CONTENT_FIELD_NAME, lengths.name_length);
        if (!store(env, out, (jsize)(1 + 2 * i), name)) goto cleanup;
        jbyteArray value = copy_bytes(env, tapirscan_content_copy, content, i,
                                      TAPIRSCAN_CONTENT_FIELD_VALUE, lengths.value_length);
        if (!store(env, out, (jsize)(2 + 2 * i), value)) goto cleanup;
    }
cleanup:
    tapirscan_content_destroy(content);
    if (bytes_type) (*env)->DeleteLocalRef(env, bytes_type);
    if (status != TAPIRSCAN_OK) throw_error(env, status, NULL);
    return (*env)->ExceptionCheck(env) ? NULL : out;
}
