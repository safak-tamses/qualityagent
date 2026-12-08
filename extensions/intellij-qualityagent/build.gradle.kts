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
}

kotlin { jvmToolchain(21) }

intellijPlatform {
    pluginConfiguration {
        ideaVersion { sinceBuild = "243" }
    }
    buildSearchableOptions = false
}
