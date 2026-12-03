# Keep native entrypoint names stable for adb smoke and JNI.
-keep class to.iris.drive.app.core.NativeCore { *; }

# ViewModelProvider reflects on the zero-arg constructor of ViewModel subclasses.
-keepclassmembers class * extends androidx.lifecycle.ViewModel {
    public <init>();
}
