@echo off
setlocal
set "APP_HOME=%~dp0"
if not defined JAVA_HOME (
  set "JAVA_EXE=java.exe"
) else (
  set "JAVA_EXE=%JAVA_HOME%\bin\java.exe"
)
set "CLASSPATH=%APP_HOME%gradle\wrapper\gradle-wrapper.jar"
"%JAVA_EXE%" -classpath "%CLASSPATH%" org.gradle.wrapper.GradleWrapperMain %*
exit /b %ERRORLEVEL%
