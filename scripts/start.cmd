@echo off
rem Starts Tastemaker for an assistant that installed this folder as a plugin.
rem The program is fetched once, from the Releases page of the repository named in plugin.json.
set VERSION=1.1.0
if not exist "%~dp0..\bin\%VERSION%.txt" powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0get.ps1" <nul 1>&2
"%~dp0..\bin\tastemaker.exe" mcp
