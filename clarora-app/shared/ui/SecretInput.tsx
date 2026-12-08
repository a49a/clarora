import { TextInput, type TextInputProps } from 'react-native';

export function SecretInput({ value = '', onChangeText, editable = true, textColor, ...props }: TextInputProps & { textColor: string }) {
  return <TextInput {...props} value={value} editable={editable} onChangeText={onChangeText}
    secureTextEntry style={{ color: textColor, padding: 0, minHeight: 24 }} />;
}
