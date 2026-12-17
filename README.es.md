# Clarora — Estudio gratuito y de código abierto para entrenar el oído con audio y vídeo reales

Idiomas: [简体中文](README.md) · [English](README.en.md) · **Español**

> **Alternativa gratuita, local y sin suscripciones a LingQ y Language Reactor**: pasa de leer frases sueltas a entender a hablantes nativos reales usando tus propios podcasts, vídeos, audiolibros y PDF/EPUB, con repetición frase a frase, subtítulos locales con Whisper, tarjetas SRS (estilo Anki) e IA con tu propia clave. **Sin cuentas ni muros de pago.**

- **Escucha intensiva y shadowing con audio y vídeo**: subtítulos frase por frase, velocidad ajustable, bucles A/B, repetición de 3/4/5/6 pasadas (con escucha a ciegas en la primera mitad), filtrado automático de efectos sonoros, búsqueda de frases y reproducción nativa.
- **Tarjetas con repaso espaciado (SM-2)**: tarjetas de vocabulario, frases, fragmentos de audio/vídeo y preguntas a la IA; importación de texto, directorios y mazos de Anki en escritorio macOS / Windows (en móvil llegan mediante Sincronización y copia de seguridad).
- **Subtítulos locales en tu dispositivo (macOS / Windows)**: modelos locales `whisper.cpp` y `SenseVoice` sin conexión — tu audio nunca sale de tu equipo. La traducción bilingüe (inglés → español o chino) usa tu API de chat. Descarga en un clic desde Ajustes.
- **IA con tu propia clave (BYOK)**: compatible con cualquier endpoint OpenAI (DeepSeek, Google AI Studio, OpenRouter, Ollama local, etc.) para resolver dudas sobre selecciones, traducir, OCR y recibir correcciones de expresión oral y escrita.
- **Mapa de estudio pixelado y herramientas de enfoque**: ruta diaria en estilo pixel art (offline o planificada con IA), modo Descubrir, temporizador de enfoque, estadísticas, meditación y modo oscuro suave para la vista.
- **Lector de documentos (macOS / Windows)**: lector integrado de PDF / EPUB / TXT con índice lateral, zoom y consultas directas a la IA sobre cualquier pasaje.
- **Copia de seguridad bajo tu control**: conecta directamente a almacenamiento S3 (como Cloudflare R2), Alibaba Cloud OSS o exporta archivos ZIP locales, sin depender de servidores cerrados.

## Qué aportas tú y qué ofrece Clarora

Clarora es una aplicación de código abierto y solo cliente: no opera una biblioteca de contenidos, cuotas o proxy de modelos ni almacenamiento en la nube oficial. El reparto es el siguiente:

| Tú aportas | El cliente Clarora ofrece |
| --- | --- |
| **Tus propios materiales de estudio**: sube o importa tus audios, vídeos, pódcasts, PDF/EPUB/TXT, subtítulos o listas de vocabulario. En escritorio puedes importar archivos locales o descargar vídeos individuales compatibles; la web solo ofrece unas muestras breves para la primera práctica y no incluye cursos ni material con derechos de terceros. | **Cliente libre y flujo de estudio local**: escritorio GPUI para macOS / Windows y apps móviles React Native para Android / iOS; escucha intensiva de audio/vídeo frase por frase, escucha a ciegas y repeticiones, fragmentos A/B, importación/exportación de subtítulos, búsqueda de patrones, tarjetas SM-2, lector PDF/EPUB/TXT, práctica oral y escrita, OCR, temporizador de enfoque y estadísticas. |
| **Tu propio modelo de traducción e IA**: la traducción de subtítulos, el asistente, la corrección de escritura/expresión oral y el OCR requieren tu propia API compatible con OpenAI (Base URL, ID del modelo, API Key) o una cuenta de modelo autorizada compatible con la versión instalada. Clarora no ofrece cuotas, claves ni proxy; las tarifas y condiciones las fija el proveedor que elijas. | **Gestión de solicitudes de IA y voz local**: el cliente prepara el contexto, adjunta citas, muestra respuestas en streaming y las guarda; permite descargar dentro de la app modelos locales Whisper / SenseVoice para transcripción y Kokoro para síntesis de voz (los pesos no están en el instalador y requieren internet y espacio en disco). Sin IA remota siguen funcionando la importación, reproducción, repaso, transcripción local y voz local. |
| **Tu propio almacenamiento en la nube**: las copias y la sincronización entre dispositivos requieren almacenamiento de objetos compatible con S3 (como Cloudflare R2 o MinIO) o un Bucket, Endpoint, región y claves de Alibaba Cloud OSS. Clarora no ofrece espacio en la nube, cuenta ni servidor oficial. | **Cliente de copias y sincronización**: exportación e importación ZIP local, verificación de adjuntos, copias en la nube por versiones y fusión al restaurar; sincronización incremental S3/R2 en escritorio y copias compatibles con OSS. Los datos permanecen en tu equipo o en tu bucket; el transporte usa HTTPS y aún no ofrece cifrado de extremo a extremo. |

- La web solo ofrece unas muestras para la primera práctica; Clarora no aloja tus materiales, el servicio de modelos ni tu almacenamiento en la nube.
- El alcance anterior resume el conjunto del cliente; escritorio y móvil, o versiones distintas, pueden mostrar funciones y accesos diferentes. Consulta las notas de plataforma más abajo.

## Plataformas

Clarora tiene dos productos: la aplicación nativa de escritorio GPUI para macOS / Windows y la aplicación móvil React Native para Android / iOS. Las tarjetas, el audio y el progreso del escritorio se pueden combinar en móvil mediante Sincronización y copia de seguridad.

| Plataforma | Compilación | Descarga / instalación | Notas |
| --- | --- | --- | --- |
| macOS 14+ Apple Silicon | Escritorio GPUI | Descarga `Clarora-macos-arm64.dmg` desde [GitHub Releases](https://github.com/a49a/clarora/releases/latest) | Arrástralo a Aplicaciones. Si Gatekeeper bloquea el primer inicio, haz clic derecho en la app y elige «Abrir», o ejecuta `xattr -dr com.apple.quarantine /Applications/Clarora.app` |
| Windows 10 1809+ / 11 x64 | Escritorio GPUI | Prefiere `Clarora-windows-x64-setup-unsigned.exe`; portátil: `Clarora-windows-x64.zip` | Si aparece SmartScreen, elige «Más información» → «Ejecutar de todas formas»; no hace falta modo desarrollador ni scripts de instalación |
| Android | Móvil React Native | Descarga `Clarora-android.apk` desde la web o desde la Release correspondiente de GitHub | Requiere una versión que haya publicado el APK firmado; el audio y las tarjetas del escritorio llegan mediante Sincronización y copia de seguridad |
| iOS 15.1+ | Móvil React Native | Usa el enlace de TestFlight / App Store de la web; si no está disponible, la Release solo contiene `Clarora-ios-unsigned.ipa` | El IPA sin firmar debe firmarse antes de instalarlo; un IPA no significa que TestFlight / App Store esté disponible |

- Web (funciones, guías y descargas): <https://a49a.github.io/clarora-web/>
- Los instaladores de escritorio no están firmados. Los modelos de voz se descargan dentro de la app; tus datos personales de estudio permanecen en este dispositivo o en el almacenamiento que configures.
- La app móvil no incluye descarga de vídeo, importación de mazos Anki ni importación de directorios/órdenes del escritorio. Consulta [Versiones móviles](docs/mobile-releases.md) y [Notas de plataforma](docs/platform-builds.md).
- Las compilaciones RN de escritorio macOS / Windows están obsoletas; usa la app GPUI anterior. Android / iOS siguen mantenidos.

Primer uso en escritorio: abre Aprendizaje con audio para importar audio local, o Aprendizaje con vídeo para importar un vídeo local; genera subtítulos desde la barra de subtítulos si no existen. En móvil, abre Ajustes → Sincronización y copia de seguridad para combinar una copia del escritorio.

## Traducción al español

En **Ajustes → Idioma de traducción y AI · Idioma**, elige **Español**. A partir de ese momento, los subtítulos nuevos se traducen de inglés a español y los archivos bilingües se guardan con el sufijo `_es.srt` o `-es.srt`; los subtítulos existentes no se sobrescriben. El asistente de IA y las explicaciones también responderán en español. La traducción usa tu servicio de chat configurado en «AI Services».

## Desarrollo

Las compilaciones RN de escritorio macOS / Windows están obsoletas; no hay una entrada de compilación admitida. Usa el cliente GPUI. Android e iOS siguen mantenidos.

El escritorio GPUI tiene un lanzador multiplataforma:

```sh
npm run gpui
```

Requiere Node.js y Rust 1.100.1. En Windows usa el toolchain MSVC, la carga «Desktop development with C++» de Visual Studio 2022 y el Windows SDK. El lanzador ejecuta automáticamente `clarora-gpui/scripts/dev.sh` en macOS o `dev.ps1` en Windows. macOS también puede usar `make gpui` sin Node; Windows puede ejecutar directamente `powershell -File clarora-gpui/scripts/dev.ps1`.

Para móvil, requiere Node.js 24 y Android Studio o Xcode:

```sh
npm run setup
npm start
# En otra terminal, elige una plataforma móvil:
npm run android
npm run ios
```

Consulta [Notas de plataforma](docs/platform-builds.md) para pasos de compilación y limitaciones. La CI de `.github/workflows/` ejecuta comprobación de tipos y pruebas del código compartido en push/PR, y compila Android / iOS. El código compartido y las pruebas automáticas no equivalen a una aceptación en dispositivo real.

```sh
npm run typecheck
npm test
```

## Sincronización y copia de seguridad

En «Ajustes → Sincronización y copia de seguridad», rellena tipo de almacenamiento, Endpoint, Region, Bucket, Access Key y prefijo de biblioteca. Todos los dispositivos usan la misma ubicación; uno sube y otro lee versiones y combina. No hay base de datos, API ni cola de tareas que desplegar.

El modelo actual es copia versionada manual con combinación aditiva: las eliminaciones no se propagan, gana el contenido local existente, la programación de repaso toma la calificación más reciente y las estadísticas diarias el valor mayor. Cada subida es una copia completa, no una sincronización bidireccional en tiempo real.

Las copias incluyen tarjetas, adjuntos de audio/vídeo, subtítulos, favoritos, programación de repaso, estadísticas, OCR y resultados de shadowing. No incluyen credenciales, ajustes del dispositivo, vídeos recientes no favoritos, borradores de chat, imágenes OCR originales ni grabaciones de shadowing. En macOS / Windows las credenciales se guardan en el llavero del sistema; en móvil, en la base de datos local de la app; la copia en la nube usa HTTPS pero no cifrado de extremo a extremo.

Consulta [Notas de sincronización de almacenamiento](docs/storage-sync.md) para configuración, permisos, formatos y estrategia de restauración.

## IA

Configura una Base URL compatible con OpenAI, una API Key y un modelo en «Ajustes → Servicios de IA». El chat/traducción usa `/chat/completions`; el OCR requiere un modelo de visión; la transcripción usa `/audio/transcriptions` con `verbose_json` y `segments`. Puedes configurar chat y transcripción por separado o usar un endpoint compatible autoalojado.

Los modelos locales intercambian precisión por velocidad. Para inglés, empieza con `small.en`; `medium.en` es más preciso pero más lento. Para audio chino o multilingüe usa `small`, SenseVoice o `large-v3-turbo`; los modelos `.en` son solo para inglés.

Los resultados de OCR y shadowing se guardan localmente. La puntuación de shadowing compara el texto reconocido con la frase de referencia; no es una evaluación acústica de pronunciación. Sin IA configurada, la importación, la reproducción y el repaso local siguen funcionando.

## Apoya a Clarora

Si Clarora te ayuda a aprender, puedes invitarme a un café. Las donaciones son opcionales y no afectan a ninguna función.

<table>
  <tr>
    <th align="center">Alipay</th>
    <th align="center">WeChat</th>
  </tr>
  <tr>
    <td align="center"><img src="docs/assets/alipay.png" alt="Código QR de donación de Alipay" width="240" /></td>
    <td align="center"><img src="docs/assets/wechat-pay.png" alt="Código QR de donación de WeChat" width="240" /></td>
  </tr>
</table>

## Estructura del repositorio

| Ruta | Contenido |
| --- | --- |
| `clarora-app/` | Cliente React Native para cuatro plataformas, capa de datos compartida, almacenamiento de objetos y adaptadores de IA |
| `tool/` | Herramienta de generación de iconos del cliente |
| `docs/` | Documentación de compilación y sincronización de almacenamiento |

La licencia raíz conserva el aviso BSD-3-Clause existente. Los datos de ejemplo del grafo RN son originales de este proyecto; las listas de palabras de terceros y los materiales personales no se distribuyen con el código fuente.

Importación de Anki en escritorio: en macOS / Windows elige «Anki Import» en la página de tarjetas. Admite mazos y archivos `.txt` / `.tsv`; consulta [Notas de importación](docs/anki-import.md) para formatos, reglas y limitaciones.
