@echo off
rem A stand-in superci-host for the app's pictures: its service is the app's, and the rest succeeds.
if "%1"=="--version" echo superci-host 0.27.0& exit /b 0
if "%1 %2"=="service retrieve" echo {"service":true,"by_app":true}& exit /b 0
exit /b 0
