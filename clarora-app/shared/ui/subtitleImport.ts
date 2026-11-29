import { Alert, Platform } from 'react-native';
import type { TargetLang } from '../data/language';
import type { SubtitleImport } from '../data/subtitles';
import { uiText } from '../data/uiLanguage';

export function translationName(lang: TargetLang) {
  return lang === 'es' ? uiText('西班牙语', 'español') : uiText('中文', 'chino');
}

export function chooseSubtitleImport(lang: TargetLang, onChoose: (mode: SubtitleImport) => void) {
  const name = translationName(lang);
  Alert.alert(
    uiText('导入字幕', 'Importar subtítulos'),
    lang === 'es'
      ? uiText(
        '双语字幕先写英文，再写西语。多行英文与西语之间用单独一行 --- 分隔。',
        'En los subtítulos bilingües, pon primero el inglés. Si ocupa varias líneas, separa los idiomas con una línea que contenga ---.',
      )
      : uiText('选择文件里包含的字幕轨道。', 'Selecciona los idiomas que contiene el archivo.'),
    [
      ...(Platform.OS === 'android' ? [] : [{ text: uiText('取消', 'Cancelar'), style: 'cancel' as const }]),
      { text: uiText('仅英文', 'Solo inglés'), onPress: () => onChoose('english') },
      { text: uiText(`仅${name}`, `Solo ${name}`), onPress: () => onChoose('translation') },
      { text: uiText(`双语（英文 + ${name}）`, `Bilingüe (inglés + ${name})`), onPress: () => onChoose('bilingual') },
    ],
    { cancelable: true },
  );
}
