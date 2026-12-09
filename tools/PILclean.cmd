@echo off
setlocal
pushd "%~dp0.."
where py >nul 2>nul
if errorlevel 1 goto python
py -3 "tools\clean_runtime.py" %*
goto done
:python
python "tools\clean_runtime.py" %*
:done
set "cleanResult=%errorlevel%"
popd
exit /b %cleanResult%
