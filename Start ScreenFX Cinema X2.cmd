@echo off
cd /d "%~dp0"
echo Starting ScreenFX Cinema X2 deep-room immersion...
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe /IM AlienFXSubAgent.exe /IM FxDisplayService.exe >nul 2>&1
timeout /t 2 /nobreak >nul
"screenfx.exe" --fps 60 --lighting-fps 36 --brightness 1.22 --saturation 1.68 --smoothing 0.12 --cinema-x2
echo.
echo ScreenFX Cinema X2 stopped. Press any key to close.
pause
