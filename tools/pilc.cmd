@echo off
setlocal enabledelayedexpansion
rem Compile a DOS, static Linux i386 ELF32 or Win32 x86 PE32 application.
rem Defaults: --pil, --force, --no-copy-runtime, --output-dir . (current directory).
rem Uses the current dine.dll from PIL_RUNTIME or PATH (not copied into output dir).

if "%~1"=="" goto :usage
if "%~1"=="/?" goto :usage
if /i "%~1"=="-h" goto :usage
if /i "%~1"=="--help" goto :usage

rem Locate tools\compile_application.py via PIL_HOME, script dir, or pil.exe on PATH.
set "PIL_SCRIPT="
if defined PIL_HOME if exist "%PIL_HOME%\tools\compile_application.py" set "PIL_SCRIPT=%PIL_HOME%\tools\compile_application.py"
if not defined PIL_SCRIPT if exist "%~dp0compile_application.py" set "PIL_SCRIPT=%~dp0compile_application.py"
if not defined PIL_SCRIPT if exist "%~dp0tools\compile_application.py" set "PIL_SCRIPT=%~dp0tools\compile_application.py"
if not defined PIL_SCRIPT (
    for /f "delims=" %%P in ('where pil.exe 2^>nul') do (
        if not defined PIL_SCRIPT (
            for %%D in ("%%~dpP..\..") do (
                if exist "%%~fD\tools\compile_application.py" set "PIL_SCRIPT=%%~fD\tools\compile_application.py"
            )
        )
    )
)
if not defined PIL_SCRIPT (
    echo pilc: cannot locate tools\compile_application.py. Set PIL_HOME or add target\release to PATH. 1>&2
    exit /b 1
)

set "INPUT=%~1"
shift

set "OUTDIR="
set "HAS_OUTDIR=0"
set "NEXT=%~1"
if defined NEXT (
    if not "!NEXT:~0,1!"=="-" (
        set "OUTDIR=!NEXT!"
        set "HAS_OUTDIR=1"
        shift
    )
)

set "EXTRA="
:collect
if "%~1"=="" goto :run
if /i "%~1"=="--output-dir" set "HAS_OUTDIR=1"
set "EXTRA=!EXTRA! "%~1""
shift
goto :collect

:run
set "OUT_ARG="
if "!HAS_OUTDIR!"=="0" (
    set "OUT_ARG=--output-dir ."
) else if defined OUTDIR (
    set "OUT_ARG=--output-dir "!OUTDIR!""
)

where py >nul 2>nul
if not errorlevel 1 (
    py -3 "!PIL_SCRIPT!" "!INPUT!" --pil --force --no-copy-runtime !OUT_ARG! !EXTRA!
    exit /b !errorlevel!
)
python "!PIL_SCRIPT!" "!INPUT!" --pil --force --no-copy-runtime !OUT_ARG! !EXTRA!
exit /b !errorlevel!

:usage
echo Usage: pilc ^<input^> [output_dir] [compile_application.py options...]
echo.
echo Inputs: DOS COM/MZ, static Linux i386 ELF32, or Win32 x86 PE32.
echo Execution depends on the system calls and imports supported by Dine.
echo Compiles to Native_^<name^>.exe using --pil, overwriting any
echo previous build in place and using dine.dll from PIL_RUNTIME / PATH without
echo copying dine.dll into the output directory.
echo.
echo Examples:
echo   pilc MAND2X.COM
echo   pilc hello.elf .\native
echo   pilc hello32.exe .\native
exit /b 0
