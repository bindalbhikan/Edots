pluginManagement {
    repositories {
        google()
        maven("https://maven-central.storage-download.googleapis.com/maven2/")      // Google's copy: Maven's own server refuses GitHub at times
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        maven("https://maven-central.storage-download.googleapis.com/maven2/")      // Google's copy: Maven's own server refuses GitHub at times
        mavenCentral()
    }
}
rootProject.name = "eDots"
include(":app")
