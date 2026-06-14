@echo off
cd /d "%~dp0"
echo Starting ScreenFX Cinema X6 auditorium...
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe /IM AlienFXSubAgent.exe /IM FxDisplayService.exe >nul 2>&1
timeout /t 2 /nobreak >nul
"screenfx.exe" --fps 60 --lighting-fps 36 --brightness 1.14 --saturation 1.70 --smoothing 0.08 --cinema-x6
echo.
echo ScreenFX Cinema X6 stopped. Press any key to close.
pause
