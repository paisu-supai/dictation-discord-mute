use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
pub fn toggle(vk: u16) -> bool {
    unsafe {
        if [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, vk]
            .into_iter()
            .any(|k| GetAsyncKeyState(k as i32) < 0)
        {
            return false;
        }
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let inputs = [key(0), key(KEYEVENTF_KEYUP)];
        let count = SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32);
        if count == 1 {
            SendInput(1, &inputs[1], size_of::<INPUT>() as i32);
        }
        count == 2
    }
}
