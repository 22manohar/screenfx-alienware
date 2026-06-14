@echo off
taskkill /F /IM screenfx.exe /IM DarfonBridge.exe /IM AudioMeter.exe >nul 2>&1
echo ScreenFX stopped.
if exist "C:\Program Files\Alienware\Alienware Command Center\Subsystems\FX\SubAgent\AlienFXSubAgent.exe" (
  start "" /b "C:\Program Files\Alienware\Alienware Command Center\Subsystems\FX\SubAgent\AlienFXSubAgent.exe"
)
timeout /t 2 /nobreak >nul
