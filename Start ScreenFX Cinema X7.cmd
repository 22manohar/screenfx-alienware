@echo off
cd /d "%~dp0"
echo Starting ScreenFX Cinema X7 intent director...
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe /IM AlienFXSubAgent.exe /IM FxDisplayService.exe >nul 2>&1
timeout /t 2 /nobreak >nul
"screenfx.exe" --fps 60 --lighting-fps 36 --brightness 1.12 --saturation 1.68 --smoothing 0.07 --cinema-x7
echo.
echo ScreenFX Cinema X7 stopped. Press any key to close.
pause
