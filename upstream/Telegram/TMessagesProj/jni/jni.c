// The AES, PBKDF2, directory and readlink JNI functions that used to live in this file and in
// utilities.cpp are implemented in Rust in TMessagesProj/jni/utilities-rs (prebuilt into
// prebuild/lib/<abi>/libtrutilities.a by prebuild/build_utilities_rust.sh). They keep the same
// Java_org_telegram_messenger_Utilities_* symbols and Java signatures. Only the library load hooks
// remain here.
#include <stdlib.h>
#include <time.h>
#include <jni.h>

int registerNativeTgNetFunctions(JavaVM *vm, JNIEnv *env);
int videoOnJNILoad(JavaVM *vm, JNIEnv *env);
int tgvoipOnJNILoad(JavaVM *vm, JNIEnv *env);
int ffmpegOnJNILoad(JavaVM *vm, JNIEnv *env);

jint JNI_OnLoad(JavaVM *vm, void *reserved) {
    (void) reserved;
	JNIEnv *env = 0;
    srand(time(NULL));
    
	if ((*vm)->GetEnv(vm, (void **) &env, JNI_VERSION_1_6) != JNI_OK) {
		return -1;
	}

    if (videoOnJNILoad(vm, env) != JNI_TRUE) {
        return -1;
    }

    if (registerNativeTgNetFunctions(vm, env) != JNI_TRUE) {
        return -1;
    }

    if (ffmpegOnJNILoad(vm, env) != JNI_TRUE) {
        return -1;
    }

    tgvoipOnJNILoad(vm, env);

	return JNI_VERSION_1_6;
}

void JNI_OnUnload(JavaVM *vm, void *reserved) {
    (void) vm;
    (void) reserved;
}
