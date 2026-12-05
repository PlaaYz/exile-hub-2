@echo off
chcp 65001 >nul
title Exile Hub 2
cd /d "%~dp0crates\eh2-app"
set "exe=%~dp0target\debug\eh2-app.exe"

rem Já aberto: o exe não pode ser recompilado enquanto roda; abrir de novo só traz a janela para frente.
tasklist /fi "imagename eq eh2-app.exe" | find /i "eh2-app.exe" >nul && (start "" "%exe%" & exit /b)

rem Instala as dependências da interface na primeira vez.
if not exist "node_modules" (
    echo Instalando as dependências da interface...
    call npm install || goto erro
)

echo Compilando a interface...
call npm run build || goto erro

rem custom-protocol embute a interface compilada no executável (sem servidor de desenvolvimento).
echo Compilando o Exile Hub 2...
cargo build -q -p eh2-app --features tauri/custom-protocol || goto erro

rem o app não tem console: esta janela fecha e fica só a do Exile Hub 2
set "log=%TEMP%\exile-hub-2-erro.log"
del "%log%" 2>nul
start "" "%exe%"
rem se o app fechar logo, mostra o motivo em vez de sumir
timeout /t 4 /nobreak >nul
tasklist /fi "imagename eq eh2-app.exe" | find /i "eh2-app.exe" >nul && exit /b
echo O Exile Hub 2 fechou logo depois de abrir.
if exist "%log%" type "%log%"
goto erro

:erro
echo.
echo Algo deu errado. A mensagem acima diz o quê.
pause
exit /b 1
