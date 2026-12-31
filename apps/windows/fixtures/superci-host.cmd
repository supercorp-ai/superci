@echo off
rem A stand-in superci-host for the app's pictures: its service is the app's, a join is let in or not (join.ps1), and the
rem rest succeeds. (What it is asked comes in quotes when it has a = in it: %~1 is it without them.)
if "%~1"=="--version" echo superci-host 0.27.0& exit /b 0
if "%~1 %~2"=="service retrieve" echo {"service":true,"by_app":true}& exit /b 0
if "%~1"=="join" goto join
exit /b 0
rem (How a join ends is how this does: `exit /b` alone says 0 to who started it.)
:join
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0join.ps1" %*
exit %ERRORLEVEL%
