@echo off
cd /d "%~dp0"
echo Starting ScreenFX screen and audio-reactive lighting...
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe /IM AlienFXSubAgent.exe >nul 2>&1
timeout /t 2 /nobreak >nul
"screenfx.exe" --fps 30 --lighting-fps 24 --brightness 1.20 --saturation 1.80 --smoothing 0.42
echo.
echo ScreenFX stopped. Press any key to close.
pause
