@echo off
cd /d "%~dp0"
echo Starting ScreenFX Cinema X3 tracked-object immersion...
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe /IM AlienFXSubAgent.exe /IM FxDisplayService.exe >nul 2>&1
timeout /t 2 /nobreak >nul
"screenfx.exe" --fps 60 --lighting-fps 36 --brightness 1.20 --saturation 1.72 --smoothing 0.10 --cinema-x3
echo.
echo ScreenFX Cinema X3 stopped. Press any key to close.
pause
