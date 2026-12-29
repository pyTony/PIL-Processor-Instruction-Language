@echo off
setlocal
set "HERE=%~dp0"
set "ROOT=%HERE%.."

where pythonw.exe >nul 2>nul
if %errorlevel%==0 (
    start "" pythonw.exe "%HERE%pil_launcher.py"
    exit /b 0
)

where python.exe >nul 2>nul
if %errorlevel%==0 (
    start "" python.exe "%HERE%pil_launcher.py"
    exit /b 0
)

if exist "%ROOT%\target\release\pil.exe" (
    start "" "%ROOT%\target\release\pil.exe" --launcher
    exit /b 0
)

if exist "%ROOT%\target\debug\pil.exe" (
    start "" "%ROOT%\target\debug\pil.exe" --launcher
    exit /b 0
)

echo Neither Python nor a built PIL engine was found in "%ROOT%".
echo Install Rust (https://rustup.rs) and build with: cargo build --release --locked
echo Or install Python 3.10+ (with Tk) to use the graphical launcher and installer.
pause
exit /b 1
