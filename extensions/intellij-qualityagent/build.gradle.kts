// QualityAgent IntelliJ eklentisi (MVP Phase 5). Core ile aynı /v1 API'sini kullanır;
// iş mantığı içermez (session, Sonar, feedback ve gate Rust Core'dadır).
plugins {
    id("java")
    id("org.jetbrains.kotlin.jvm") version "2.1.20"
    id("org.jetbrains.intellij.platform") version "2.5.0"
}

group = "io.qualityagent"
version = "0.1.0"

repositories {
    mavenCentral()
    intellijPlatform { defaultRepositories() }
}

dependencies {
    intellijPlatform {
        intellijIdeaCommunity("2024.3.5")
    }
    // Saf mantık testleri (GateLogic); platform test framework'ü gerektirmez.
    testImplementation("junit:junit:4.13.2")
}

kotlin { jvmToolchain(21) }

intellijPlatform {
    pluginConfiguration {
        ideaVersion { sinceBuild = "243" }
    }
    buildSearchableOptions = false
}

// GateLogic'in saf birim testleri: IntelliJ test çalışma zamanı olmadan, düz JUnit ile çalışır
// (`./gradlew unitTest`). Platform bileşenleri gerektiren testler `test` görevini kullanır.
val unitTest by tasks.registering(Test::class) {
    description = "Runs pure unit tests without the IntelliJ test runtime."
    group = "verification"
    testClassesDirs = sourceSets["test"].output.classesDirs
    classpath = sourceSets["test"].output + sourceSets["main"].output +
        configurations["testCompileClasspath"]
    useJUnit()
}
