@echo off
chcp 65001 >nul
title Exile Hub 2
cd /d "%~dp0"

rem Quando o eh2-app (fase 4) existir, abre a janela; até lá mostra o log lido ao vivo.
if exist "crates\eh2-app\Cargo.toml" (
    echo Compilando e abrindo o Exile Hub 2...
    cargo run -q -p eh2-app
    if errorlevel 1 pause
    exit /b
)

echo ================================================================
echo  Exile Hub 2 - pré-visualização
echo.
echo  A janela do app ainda não existe (é a fase 4).
echo  Por enquanto isto mostra, ao vivo, o que o núcleo lê do
echo  Client.txt do Path of Exile 2: troca de área, level up, morte.
echo.
echo  Abra o jogo e ande pelas áreas. Feche esta janela para sair.
echo ================================================================
echo.
cargo run -q -p eh2-core --example tail
pause
