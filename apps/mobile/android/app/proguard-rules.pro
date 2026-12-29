# 保留行号与源文件名，便于排查 Release 崩溃堆栈
-keepattributes SourceFile,LineNumberTable

# Capacitor 插件及其反射调用的方法和回调（capacitor-android 已有 consumer rules，此处显式兜底）
-keep @com.getcapacitor.annotation.CapacitorPlugin public class * {
    public <init>();
    @com.getcapacitor.PluginMethod public <methods>;
    @com.getcapacitor.annotation.ActivityCallback <methods>;
    @com.getcapacitor.annotation.PermissionCallback <methods>;
}

# Apache POI 与 Log4j API 引用的桌面 JDK / OSGi / 静态分析注解在 Android 上不存在
-dontwarn java.awt.**
-dontwarn org.osgi.framework.**
-dontwarn aQute.bnd.annotation.**
-dontwarn edu.umd.cs.findbugs.annotations.**

# Log4j API 通过 ServiceLoader 间接加载的属性源
-keep class org.apache.logging.log4j.util.EnvironmentPropertySource { public <init>(); }
-keep class org.apache.logging.log4j.util.SystemPropertiesPropertySource { public <init>(); }
