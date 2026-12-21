rootProject.name = "java-springboot-ffi-demo"

// 引入可复用 Java FFI 公共库（flystem-ffi-core + flystem-ffi-spring-boot-starter）
includeBuild("../../java")

// 共享 Rust dylib 宿主包（全局唯一 1 份 flystem_native_host.dll + std-*.dll；模式 1 下也可把所有插件库集中打入此包）
include(":flystem-native-host-bundle")
project(":flystem-native-host-bundle").projectDir = file("rust-modules/host-bundle")

// 两个独立编译的业务插件 Starter（共享同一个 flystem_native_host 的 axum + tokio 运行时）
include(":catalog-ffi-spring-boot-starter")
project(":catalog-ffi-spring-boot-starter").projectDir = file("rust-modules/catalog-ffi/catalog-ffi-spring-boot-starter")

include(":note-ffi-spring-boot-starter")
project(":note-ffi-spring-boot-starter").projectDir = file("rust-modules/note-ffi/note-ffi-spring-boot-starter")
