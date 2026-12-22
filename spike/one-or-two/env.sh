# Sourced by the scripts, from this directory: the runtime as one object for
# the AOT paths and as a dylib for the JIT paths, and Apple's own linker.
: "${OOT_DIR:?set OOT_DIR to a scratch directory}"
OOT_LD=$(env -u DEVELOPER_DIR -u SDKROOT /usr/bin/xcrun -f ld)
OOT_SDK=$(env -u DEVELOPER_DIR -u SDKROOT /usr/bin/xcrun --show-sdk-path)
OOT_RT=$OOT_DIR/rt.o
OOT_RT_DYLIB=$OOT_DIR/rt.dylib
oot_mac="-arch arm64 -platform_version macos 15.0 15.0"
oot_a=$(find target/release/build -name libagl_rt.a | xargs ls -t | head -1)
eval "\"$OOT_LD\" -r $oot_mac \"$oot_a\" -all_load -o \"$OOT_RT\""
clang -O2 -mmacosx-version-min=15.0 -c rtshim.c -o "$OOT_DIR/rtshim.o"
eval "\"$OOT_LD\" -dylib $oot_mac -syslibroot \"$OOT_SDK\" -lSystem \"$OOT_RT\" \"$OOT_DIR/rtshim.o\" -o \"$OOT_RT_DYLIB\""
export OOT_LD OOT_SDK OOT_RT OOT_RT_DYLIB
