dependencies {
    api(project(":flystem-ffi-core"))

    implementation("org.springframework.boot:spring-boot-autoconfigure:3.4.3")
    compileOnly("org.springframework.boot:spring-boot-starter-web:3.4.3")
    compileOnly("org.springframework.boot:spring-boot-starter-jdbc:3.4.3")
    compileOnly("org.springframework.boot:spring-boot-starter-security:3.4.3")

    testImplementation("org.springframework.boot:spring-boot-starter-test:3.4.3")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}
