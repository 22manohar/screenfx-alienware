@echo off
cd /d "%~dp0"
echo Starting ScreenFX stable screen-reactive lighting...
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe /IM AlienFXSubAgent.exe >nul 2>&1
timeout /t 2 /nobreak >nul
"screenfx.exe" --fps 20 --lighting-fps 20 --brightness 1.20 --saturation 2.00 --smoothing 0.72 --no-audio
echo.
echo ScreenFX stopped. Press any key to close.
pause
