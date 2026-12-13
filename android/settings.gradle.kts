pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
        // rustls-platform-verifier's Java part (Android's trust store for the Rust TLS stack),
        // published by its authors this way rather than on Maven Central. Only that one
        // artifact is taken from here.
        exclusiveContent {
            forRepository {
                maven { url = uri("https://github.com/rustls/rustls-platform-verifier/raw/maven-archive/android-release-support/maven/") }
            }
            filter { includeGroup("org.rustls") }
        }
    }
}
rootProject.name = "BetterSearch"
include(":app")
