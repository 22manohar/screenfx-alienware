@echo off
cd /d "%~dp0"
echo Starting ScreenFX Cinema X experimental spatial lighting...
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe /IM AlienFXSubAgent.exe /IM FxDisplayService.exe >nul 2>&1
timeout /t 2 /nobreak >nul
"screenfx.exe" --fps 60 --lighting-fps 36 --brightness 1.35 --saturation 1.75 --smoothing 0.18 --cinema-x
echo.
echo ScreenFX Cinema X stopped. Press any key to close.
pause
