plugins {
    `java-library`
    `maven-publish`
}

group = "com.flystem.ffi"
version = "0.1.0"

java {
    toolchain {
        languageVersion.set(JavaLanguageVersion.of(21))
    }
}
