plugins {
    java
    id("org.springframework.boot") version "3.4.3"
    id("io.spring.dependency-management") version "1.1.7"
}

group = "com.flystem.demo"
version = "0.1.0"

java {
    toolchain {
        languageVersion.set(JavaLanguageVersion.of(21))
    }
}

repositories {
    mavenCentral()
}

dependencies {
    implementation("org.springframework.boot:spring-boot-starter-web")
    implementation("org.springframework.boot:spring-boot-starter-data-jpa")
    // 1. 全局共享 Rust dylib 宿主包（唯一 1 份 axum + tokio + sea-orm + std）
    runtimeOnly(project(":flystem-native-host-bundle"))
    // 2. 两个独立业务插件 Starter（各自带统一 rustc + Cargo.lock 编译的插件库，零重复运行时）
    implementation(project(":catalog-ffi-spring-boot-starter"))
    implementation(project(":note-ffi-spring-boot-starter"))

    runtimeOnly("com.h2database:h2")

    testImplementation("org.springframework.boot:spring-boot-starter-test")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.withType<Test> {
    useJUnitPlatform()
}
