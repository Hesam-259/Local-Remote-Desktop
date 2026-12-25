# Third-party licenses

Local Remote Desktop 0.2.0 includes the third-party Rust crates listed below.

This list is generated from the Cargo dependency graph (`cargo metadata`) and the
`license` field of each crate's own manifest. It covers 627 non-workspace packages.

Each crate remains under its own license. When a crate offers a choice of licenses,
the project uses it under one of the offered alternatives that is compatible with
the GPL-3.0-only distribution of the combined application (MIT, Apache-2.0, BSD,
ISC, Zlib, BSL-1.0, Unlicense, 0BSD, CC0-1.0 and similar permissive licenses are
GPL-3.0-compatible).

The `lrd-gui` crate and the combined `lrd-desktop` binary are distributed under
**GPL-3.0-only** (see `LICENSE`); the core library crates and the `lrd`/`lrdd`
binaries are distributed under **MIT** (see `LICENSE-MIT`).

## Slint GUI toolkit

`slint`, `i-slint-*`, `slint-build` and `slint-macros` version 1.18.1 are licensed
under `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`.
This project uses them under the **GPL-3.0-only** option, which is why `lrd-gui` and
the combined graphical application are GPL-3.0-only. The Slint crate ships its own
license texts in `LICENSES/` inside the crate package. Commercial or royalty-free
licensing of Slint is not used by this project.

## Bundled fonts

Vazirmatn (Regular, Medium, SemiBold, Bold) is bundled in `crates/lrd-gui/fonts`
under the SIL Open Font License 1.1; the full text is in `crates/lrd-gui/fonts/OFL.txt`.

## Dependency licenses

### `MIT OR Apache-2.0` (296 packages)

accesskit 0.24.1, accesskit_atspi_common 0.19.1, accesskit_consumer 0.38.0, accesskit_ios 0.1.2, accesskit_macos 0.26.3, accesskit_unix 0.22.1, accesskit_windows 0.34.0, ahash 0.8.12, allocator-api2 0.2.21, android-activity 0.6.1, android_system_properties 0.1.7, annotate-snippets 0.12.18, anstream 1.0.0, anstyle 1.0.14, anstyle-parse 1.0.0, anstyle-query 1.1.5, anstyle-wincon 3.0.12, arboard 3.7.0, arc-swap 1.9.5, argon2 0.5.3, arrayvec 0.7.8, as-raw-xcb-connection 1.0.1, ash 0.38.0+1.3.281, async-broadcast 0.7.2, async-recursion 1.2.0, async-trait 0.1.92, base64 0.22.1, base64 0.23.1, bitflags 2.13.2, blake2 0.10.6, block-buffer 0.10.4, block-buffer 0.12.3, borsh 1.8.1, bumpalo 3.20.4, by_address 1.2.1, cc 1.11.1, cfg-if 1.0.5, chacha20 0.10.2, chrono 0.4.45, clap 4.6.7, clap_builder 4.6.7, clap_derive 4.6.7, clap_lex 1.1.1, colorchoice 1.0.5, const-field-offset 0.2.1, const-field-offset-macro 0.2.1, core-foundation 0.9.4, core-foundation-sys 0.8.7, core-graphics 0.23.2, core-graphics-types 0.1.3, countme 3.0.1, cpufeatures 0.2.17, cpufeatures 0.3.1, crc32fast 1.5.5, critical-section 1.2.0, crossbeam-channel 0.5.17, crossbeam-deque 0.8.8, crossbeam-epoch 0.9.21, crossbeam-queue 0.3.14, crossbeam-utils 0.8.23, crypto-common 0.1.7, crypto-common 0.2.2, data-url 0.3.2, deranged 0.5.9, digest 0.10.7, digest 0.11.3, displaydoc 0.2.7, document-features 0.2.12, either 1.19.0, enumflags2 0.7.12, enumflags2_derive 0.7.12, errno 0.3.14, euclid 0.22.14, fdeflate 0.3.7, field-offset 0.3.6, find-msvc-tools 0.1.15, fixedbitset 0.5.9, flate2 1.1.11, font-types 0.12.7, form_urlencoded 1.2.3, futures 0.3.34, futures-channel 0.3.34, futures-core 0.3.34, futures-executor 0.3.34, futures-io 0.3.34, futures-macro 0.3.34, futures-sink 0.3.34, futures-task 0.3.34, futures-util 0.3.34, getrandom 0.2.17, getrandom 0.3.4, getrandom 0.4.3, gif 0.14.2, glob 0.3.4, gpu-allocator 0.28.0, half 2.7.1, hashbrown 0.14.5, hashbrown 0.15.5, hashbrown 0.16.1, hashbrown 0.17.1, heck 0.5.0, hermit-abi 0.3.9, hermit-abi 0.5.3, hex 0.4.3, htmlparser 0.2.1, hybrid-array 0.4.16, iana-time-zone 0.1.65, iana-time-zone-haiku 0.1.2, idna 1.1.0, image 0.25.10, image-webp 0.2.4, is_terminal_polyfill 1.70.2, itertools 0.13.0, itertools 0.15.0, itoa 1.0.19, jni 0.22.4, jni-macros 0.22.4, jni-sys 0.3.1, jni-sys 0.4.1, jni-sys-macros 0.4.1, jobserver 0.1.35, js-sys 0.3.107, keyboard-types 0.7.0, lazy_static 1.5.1, libc 0.2.191, litrs 1.0.1, lock_api 0.4.14, log 0.4.35, lyon_algorithms 1.0.22, lyon_extra 1.1.0, lyon_geom 1.0.20, lyon_path 1.0.19, memmap2 0.9.12, naga 30.0.2, naga-types 30.0.2, ndk 0.9.0, ndk-context 0.1.1, ndk-sys 0.6.0+11769913, num-conv 0.2.2, num-traits 0.2.19, once_cell 1.21.4, once_cell_polyfill 1.70.2, ordered-stream 0.2.0, parking_lot 0.12.5, parking_lot_core 0.9.12, password-hash 0.5.0, pastey 0.2.3, percent-encoding 2.3.2, petgraph 0.8.3, pin-utils 0.1.1, piper 0.2.5, pkg-config 0.3.34, png 0.18.1, polycool 0.4.0, powerfmt 0.2.1, presser 0.3.1, prettyplease 0.2.37, proc-macro-crate 3.5.0, proc-macro2 1.0.107, profiling 1.0.18, quinn 0.11.12, quinn-proto 0.11.19, quinn-udp 0.5.16, quote 1.0.47, rand 0.10.3, rand_core 0.10.1, rand_core 0.6.4, rand_pcg 0.10.3, range-alloc 0.1.5, raw-window-metal 1.1.0, rayon 1.12.0, rayon-core 1.13.0, rcgen 0.13.2, read-fonts 0.41.0, regex 1.13.1, regex-automata 0.4.18, regex-syntax 0.8.11, renderdoc-sys 1.1.0, rowan 0.17.0, roxmltree 0.21.2, rustc_version 0.4.1, rustls-pki-types 1.16.0, rustversion 1.0.23, scopeguard 1.2.0, semver 1.0.28, serde 1.0.230, serde_core 1.0.230, serde_derive 1.0.230, serde_json 1.0.157, serde_repr 0.1.21, serde_spanned 1.1.3, sha2 0.10.9, sha2 0.11.3, shlex 1.3.0, shlex 2.0.1, signal-hook-registry 1.4.8, simdutf8 0.1.5, siphasher 1.0.4, skrifa 0.44.0, smallvec 1.16.5, smol_str 0.2.2, smol_str 0.3.7, snafu 0.8.9, snafu-derive 0.8.9, socket2 0.5.10, socket2 0.6.5, softbuffer 0.4.8, stable_deref_trait 1.2.1, static_assertions 1.1.0, syn 2.0.119, syn 3.0.10, sys-locale 0.3.2, tar 0.4.46, task-local 0.1.1, tempfile 3.27.0, text-size 1.1.1, thiserror 1.0.69, thiserror 2.0.21, thiserror-impl 1.0.69, thiserror-impl 2.0.21, time 0.3.55, time-core 0.1.9, toml 1.2.1+spec-1.1.0, toml_datetime 1.1.3+spec-1.1.0, toml_edit 0.25.19+spec-1.1.0, toml_parser 1.1.5+spec-1.1.0, toml_writer 1.2.0+spec-1.1.0, ttf-parser 0.25.1, typed-index-collections 3.5.0, typenum 1.20.1, unicase 2.10.0, unicode-bidi 0.3.18, unicode-script 0.5.9, unicode-segmentation 1.13.3, unicode-width 0.2.3, unicode-xid 0.2.6, unty 0.0.4, url 2.5.9, vtable 0.5.0, vtable-macro 0.5.0, wasm-bindgen 0.2.130, wasm-bindgen-futures 0.4.80, wasm-bindgen-macro 0.2.130, wasm-bindgen-macro-support 0.2.130, wasm-bindgen-shared 0.2.130, web-sys 0.3.107, web-time 1.1.0, webbrowser 1.2.7, weezl 0.1.12, wgpu 30.0.2, wgpu-core 30.0.2, wgpu-core-deps-apple 30.0.2, wgpu-core-deps-windows-linux-android 30.0.2, wgpu-hal 30.0.2, wgpu-naga-bridge 30.0.2, wgpu-types 30.0.2, windows 0.62.2, windows-collections 0.3.2, windows-core 0.62.2, windows-future 0.3.2, windows-implement 0.60.2, windows-interface 0.59.3, windows-link 0.101.0, windows-link 0.2.1, windows-numerics 0.3.1, windows-result 0.4.1, windows-strings 0.5.1, windows-sys 0.101.0, windows-sys 0.48.0, windows-sys 0.52.0, windows-sys 0.59.0, windows-sys 0.61.2, windows-targets 0.48.5, windows-targets 0.52.6, windows-threading 0.2.1, windows_aarch64_gnullvm 0.48.5, windows_aarch64_gnullvm 0.52.6, windows_aarch64_msvc 0.48.5, windows_aarch64_msvc 0.52.6, windows_i686_gnu 0.48.5, windows_i686_gnu 0.52.6, windows_i686_gnullvm 0.52.6, windows_i686_msvc 0.48.5, windows_i686_msvc 0.52.6, windows_x86_64_gnu 0.48.5, windows_x86_64_gnu 0.52.6, windows_x86_64_gnullvm 0.48.5, windows_x86_64_gnullvm 0.52.6, windows_x86_64_msvc 0.48.5, windows_x86_64_msvc 0.52.6, wl-clipboard-rs 0.9.5, write-fonts 0.50.0, x11rb 0.13.2, x11rb-protocol 0.13.2, xattr 1.7.0, yasna 0.5.2

### `MIT` (127 packages)

android-properties 0.2.2, bincode 2.0.1, block2 0.5.1, block2 0.6.2, bytes 1.12.1, calloop 0.13.0, calloop 0.14.5, calloop-wayland-source 0.3.0, cfg_aliases 0.2.2, clru 0.6.3, color_quant 1.1.0, combine 4.6.10, convert_case 0.10.0, crunchy 0.2.4, derive_more 2.1.1, derive_more-impl 2.1.1, dispatch 0.2.0, dlib 0.5.3, drm 0.14.1, drm-ffi 0.9.1, drm-fourcc 2.2.0, drm-sys 0.8.1, endi 1.1.1, float-cmp 0.9.0, fontdb 0.24.0, generic-array 0.14.7, glutin-winit 0.5.0, grid 1.0.1, harfrust 0.12.0, imagesize 0.15.0, input 0.10.0, input-sys 1.19.0, libm 0.2.16, libredox 0.1.25, libseat 0.2.4, libseat-sys 0.2.0, libudev-sys 0.1.4, memoffset 0.9.1, mio 1.2.4, natord 1.0.9, nix 0.31.3, nom 7.1.3, nom 8.0.0, objc-sys 0.3.5, objc2 0.5.3, objc2 0.6.5, objc2-app-kit 0.2.2, objc2-cloud-kit 0.2.2, objc2-contacts 0.2.2, objc2-core-data 0.2.2, objc2-core-image 0.2.2, objc2-core-location 0.2.2, objc2-encode 4.1.0, objc2-foundation 0.2.2, objc2-foundation 0.3.2, objc2-link-presentation 0.2.2, objc2-metal 0.2.2, objc2-quartz-core 0.2.2, objc2-symbols 0.2.2, objc2-ui-kit 0.2.2, objc2-uniform-type-identifiers 0.2.2, objc2-user-notifications 0.2.2, orbclient 0.3.55, ordered-float 5.5.1, os_pipe 1.2.3, pem 3.0.6, phf 0.13.1, phf_generator 0.13.1, phf_macros 0.13.1, phf_shared 0.13.1, pico-args 0.5.0, pin-weak 1.1.0, pulldown-cmark 0.13.6, quick-xml 0.41.0, redox_syscall 0.4.1, redox_syscall 0.5.18, redox_syscall 0.9.5, rgb 0.8.53, rspolib 0.1.2, sctk-adwaita 0.10.1, simd-adler32 0.3.10, skia-bindings 0.153.3, skia-safe 0.153.3, slab 0.4.12, smithay-client-toolkit 0.19.2, strict-num 0.1.1, strsim 0.11.1, strum 0.28.0, strum_macros 0.28.0, synstructure 0.14.0, taffy 0.10.1, tokio 1.54.1, tokio-macros 2.7.2, tracing 0.1.44, tracing-attributes 0.1.31, tracing-core 0.1.36, tree_magic_mini 3.2.2, udev 0.9.3, uds_windows 1.2.1, wayland-backend 0.3.17, wayland-client 0.31.15, wayland-csd-frame 0.3.0, wayland-cursor 0.31.14, wayland-protocols 0.32.13, wayland-protocols-plasma 0.3.12, wayland-protocols-wlr 0.3.12, wayland-scanner 0.31.11, wayland-sys 0.31.11, winnow 1.0.5, x11-dl 2.21.0, xcursor 0.3.11, xkbcommon 0.9.0, xkbcommon-dl 0.4.2, xml-rs 0.8.29, xmlwriter 0.1.0, yeslogic-fontconfig-sys 6.0.1, zbus 5.19.0, zbus-lockstep 0.5.2, zbus-lockstep-macros 0.5.2, zbus_macros 5.19.0, zbus_names 4.3.5, zbus_xml 5.2.1, zcheapstr 1.2.0, zmij 1.0.23, zvariant 5.15.1, zvariant_derive 5.15.1, zvariant_utils 4.2.0

### `Apache-2.0 OR MIT` (57 packages)

async-channel 2.5.0, async-executor 1.14.1, async-io 2.6.0, async-lock 3.5.0, async-process 2.5.0, async-signal 0.2.14, async-task 4.7.1, atomic-waker 1.1.2, atspi 0.29.0, atspi-common 0.13.0, atspi-proxies 0.13.0, autocfg 1.5.1, base64ct 1.8.3, bit-set 0.10.0, bit-vec 0.9.1, blocking 1.7.0, concurrent-queue 2.5.0, ctor 0.10.1, dtor 0.8.1, ed25519 3.0.0, equivalent 1.0.3, event-listener 5.4.2, event-listener-strategy 0.5.4, fastrand 2.5.0, fontique 0.11.1, futures-lite 2.6.1, idna_adapter 1.2.2, indexmap 2.14.2, kurbo 0.13.1, linebender_resource_handle 0.1.1, muda 0.19.3, parking 2.2.1, parlance 0.1.1, parley 0.11.1, parley_data 0.11.1, pin-project 1.1.13, pin-project-internal 1.1.13, pin-project-lite 0.2.19, polling 3.11.0, portable-atomic 1.15.0, portable-atomic-util 0.2.8, resvg 0.48.1, rustc-hash 2.1.3, signature 3.0.0, simd_cesu8 1.2.1, simplecss 0.2.2, spin_on 0.1.1, svgtypes 0.16.2, swash 0.2.10, usvg 0.48.1, utf8_iter 1.1.0, utf8parse 0.2.2, utf_types 1.0.0, uuid 1.29.2, yazi 0.2.2, zeno 0.3.3, zeroize 1.9.1

### `Unicode-3.0` (27 packages)

fixed_decimal 0.7.3, icu_collections 2.4.0, icu_decimal 2.4.0, icu_decimal_data 2.4.0, icu_locale_core 2.4.0, icu_locale_fallback 2.4.0, icu_locale_fallback_data 2.4.0, icu_normalizer 2.4.0, icu_normalizer_data 2.4.0, icu_plurals 2.4.0, icu_plurals_data 2.4.0, icu_properties 2.4.0, icu_properties_data 2.4.0, icu_provider 2.4.0, icu_segmenter 2.4.0, icu_segmenter_data 2.4.0, litemap 0.8.3, potential_utf 0.1.6, tinystr 0.8.5, writeable 0.6.4, yoke 0.8.4, yoke-derive 0.8.4, zerofrom 0.1.8, zerofrom-derive 0.1.8, zerotrie 0.2.5, zerovec 0.11.9, zerovec-derive 0.11.7

### `Apache-2.0` (16 packages)

ab_glyph 0.2.32, ab_glyph_rasterizer 0.1.10, accesskit_winit 0.33.2, clang-sys 1.9.1, codespan-reporting 0.13.1, gethostname 1.1.0, gl_generator 0.14.0, glutin 0.32.3, glutin_egl_sys 0.7.1, glutin_glx_sys 0.6.1, glutin_wgl_sys 0.6.1, khronos_api 3.1.0, owned_ttf_parser 0.25.1, spirv 0.4.0+sdk-1.4.341.0, unicode-linebreak 0.1.5, winit 0.30.13

### `MIT/Apache-2.0` (14 packages)

bitflags 1.3.2, curve25519-dalek-derive 0.1.1, downcast-rs 1.2.1, filetime 0.2.29, foreign-types 0.5.0, foreign-types-macros 0.2.4, foreign-types-shared 0.3.1, minimal-lexical 0.2.1, plain 0.2.3, quick-error 2.0.1, scoped-tls 1.0.1, scoped-tls-hkt 0.1.5, unicode-vo 0.1.0, version_check 0.9.5

### `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` (13 packages)

i-slint-backend-linuxkms 1.18.1, i-slint-backend-selector 1.18.1, i-slint-backend-testing 1.18.1, i-slint-backend-winit 1.18.1, i-slint-common 1.18.1, i-slint-compiler 1.18.1, i-slint-core 1.18.1, i-slint-core-macros 1.18.1, i-slint-renderer-skia 1.18.1, i-slint-renderer-software 1.18.1, slint 1.18.1, slint-build 1.18.1, slint-macros 1.18.1

### `Zlib OR Apache-2.0 OR MIT` (12 packages)

bytemuck 1.25.2, bytemuck_derive 1.12.1, dispatch2 0.3.1, objc2-app-kit 0.3.2, objc2-core-foundation 0.3.2, objc2-core-graphics 0.3.2, objc2-core-text 0.3.2, objc2-io-surface 0.3.2, objc2-metal 0.3.2, objc2-quartz-core 0.3.2, objc2-ui-kit 0.3.2, tinyvec 1.13.3

### `MIT OR Apache-2.0 OR Zlib` (10 packages)

cursor-icon 1.2.0, glow 0.18.0, lru-slab 0.1.3, raw-window-handle 0.6.2, tiny-xlib 0.2.5, xkeysym 0.2.1, zune-core 0.4.12, zune-core 0.5.3, zune-jpeg 0.4.21, zune-jpeg 0.5.15

### `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` (9 packages)

io-lifetimes 1.0.11, linux-raw-sys 0.12.1, linux-raw-sys 0.4.15, linux-raw-sys 0.9.4, rustix 0.38.44, rustix 1.1.6, wasi 0.11.1+wasi-snapshot-preview1, wasip2 1.0.4+wasi-0.2.12, wit-bindgen 0.57.1

### `BSD-3-Clause` (8 packages)

bindgen 0.72.1, curve25519-dalek 5.1.0, ed25519-dalek 3.0.0, subtle 2.6.1, tiny-skia 0.11.4, tiny-skia 0.12.0, tiny-skia-path 0.11.4, tiny-skia-path 0.12.0

### `Unlicense OR MIT` (4 packages)

aho-corasick 1.1.5, byteorder-lite 0.1.0, memchr 2.8.3, winapi-util 0.1.11

### `Zlib` (4 packages)

foldhash 0.1.5, foldhash 0.2.0, slotmap 1.1.1, zlib-rs 0.6.8

### `ISC` (3 packages)

libloading 0.8.9, rustls-webpki 0.103.17, untrusted 0.9.0

### `Apache-2.0/MIT` (2 packages)

cexpr 0.6.0, rustc-hash 1.1.0

### `BSD-2-Clause OR Apache-2.0 OR MIT` (2 packages)

zerocopy 0.8.63, zerocopy-derive 0.8.63

### `BSD-3-Clause OR Apache-2.0` (2 packages)

moxcms 0.8.1, pxfm 0.1.30

### `BSD-3-Clause OR MIT OR Apache-2.0` (2 packages)

num_enum 0.7.6, num_enum_derive 0.7.6

### `BSL-1.0` (2 packages)

clipboard-win 5.5.0, error-code 3.4.0

### `MIT OR Apache-2.0 OR LGPL-2.1-or-later` (2 packages)

r-efi 5.3.0, r-efi 6.0.0

### `MIT OR Zlib OR Apache-2.0` (2 packages)

miniz_oxide 0.8.9, miniz_oxide 0.9.1

### `Unlicense/MIT` (2 packages)

same-file 1.0.6, walkdir 2.5.1

### `(MIT OR Apache-2.0) AND IJG` (1 packages)

jpeg-encoder 0.6.1

### `(MIT OR Apache-2.0) AND Unicode-3.0` (1 packages)

unicode-ident 1.0.27

### `0BSD OR MIT OR Apache-2.0` (1 packages)

adler2 2.0.1

### `Apache-2.0 AND ISC` (1 packages)

ring 0.17.14

### `Apache-2.0 AND MIT` (1 packages)

dpi 0.1.2

### `Apache-2.0 OR ISC OR MIT` (1 packages)

rustls 0.23.49

### `BSD-2-Clause` (1 packages)

arrayref 0.3.9

### `CC0-1.0 OR Apache-2.0` (1 packages)

imgref 1.12.3

### `MIT / Apache-2.0` (1 packages)

cgl 0.3.2

### `MIT OR Apache-2.0 OR BSD-1-Clause` (1 packages)

fiat-crypto 0.3.0

### `Unlicense` (1 packages)

ksni 0.3.7

## Notes

- This document is a summary of declared license identifiers, not a legal opinion.
- `jpeg-encoder` includes an IJG-style license in addition to MIT/Apache-2.0; the
  crate ships its full notice in its package.
- Platform-specific crates that are not built on a given target (for example the
  `windows-*` crates on Linux) are still listed because they are part of the
  locked dependency graph for Windows builds.
- Full license texts for any crate can be obtained from that crate's package on
  crates.io or from the Cargo registry cache after `cargo fetch`.
