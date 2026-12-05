@echo off
chcp 65001 >nul
title Exile Hub 2
cd /d "%~dp0crates\eh2-app"

rem Instala as dependências da interface na primeira vez.
if not exist "node_modules" (
    echo Instalando as dependências da interface...
    call npm install || goto erro
)

echo Compilando a interface...
call npm run build || goto erro

rem custom-protocol embute a interface compilada no executável (sem servidor de desenvolvimento).
echo Compilando e abrindo o Exile Hub 2...
rem stderr e codigo de saida vao para abrir.log, para dar para ver o que houve sem a janela.
cargo run -q -p eh2-app --features tauri/custom-protocol 2> "%~dp0abrir.log"
set saida=%errorlevel%
echo [%date% %time%] saida %saida%>> "%~dp0abrir.log"
if not "%saida%"=="0" (type "%~dp0abrir.log" & goto erro)
exit /b

:erro
echo.
echo Algo deu errado. A mensagem acima diz o quê.
pause
exit /b 1
