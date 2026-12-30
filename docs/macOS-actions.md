# Mac 版的 31 项动作

下表列出每个上游动作的正常路径和定位测试所需的函数名。重复出现的函数在同一次交互里断言了多个动作。这里的“通过”指对应的引擎测试和独立的停止测试。真实模型能否选对动作、目标应用会如何响应，需要在相应账号和桌面上另行验收。

| 动作 | 观察点 | 正常路径的测试函数 |
| --- | --- | --- |
| Click | 移动到目标，左键按下、松开并归还指针 | `click_after_aim` |
| DoubleClick | 同一位置连续按下、释放两次 | `click_after_aim` |
| RightClick | 右键释放，指针返回起点 | `mac_context_click_releases_the_secondary_button_and_returns_home` |
| Move | 停在悬停点，后续操作接续 | `hovering_parks_the_pointer_until_the_next_step` |
| Drag | 带按键经过拖动路径，到达末端后释放 | `dragging_takes_the_pointer_all_the_way_and_brings_it_back` |
| Hold | 组合键在连续步骤间保持 | `held_keys_stay_for_the_steps_that_follow` |
| Release | 释放程序持有的键并归还控制 | `held_keys_stay_for_the_steps_that_follow` |
| Scroll | 对目标窗口输出有方向的滚轮增量 | `click_after_aim` |
| Type | Unicode 文字和组合键互不混淆 | `keys_text_and_refusals` |
| Hotkey | 组合键按下与释放顺序，拒绝冲突 | `keys_text_and_refusals` |
| OpenApp | 模拟匹配应用并激活，唯一匹配才切换，同一进程内换窗也需重看 | `mac_native_launch_and_window_change_require_a_new_observation` |
| Pause | 从前一个步骤计时，期间可打断 | `a_pause_counts_from_the_step_before_and_can_be_cut_short` |
| Wait | 等待结束后取得下一幅画面 | `a_wait_at_the_end_brings_the_next_picture` |
| AskConfirm | 确认前不执行，确认后只放行对应操作 | `mac_approval_releases_one_specific_action_only` |
| SwitchDisplay | 请求另一屏画面，后续坐标改用该屏 | `the_model_can_look_at_the_other_display_and_click_there` |
| LookBack | 从当前任务取回已有页面，处理过期页号 | `earlier_screens_can_be_seen_again_for_a_while` |
| PastDays | 查询指定日期的历史任务，拒绝无效日期 | `a_task_that_is_over_is_written_down_and_can_be_looked_up` |
| Remember | 根据用户说过的内容更新个人偏好 | `a_wish_is_taken_from_the_words_of_the_user_alone` |
| LookCloser | 请求局部清晰画面，保持目标变化检查 | `an_answer_is_sent_back_only_once_in_a_row_because_its_target_changed` |
| Watch | 检查选定区域刚才的动态变化 | `alone_it_shows_what_has_just_been` |
| Task | 任务名称、暂存与继续 | `a_task_that_was_put_off_is_taken_up_again_with_its_name_and_notes` |
| TakeNote | 当前任务笔记可用于后续步骤 | `what_the_model_notes_is_there_for_all_later_steps` |
| Reply | 显示回复，完成任务后可再次查看 | `an_answer_after_typing_ends_the_task_and_can_be_shown_again` |
| Draw | 同一回答绘制多个标注后核对画面 | `several_marks_of_one_answer_are_drawn_and_checked_once` |
| Label | 图形旁显示文字，保留标注标识 | `several_marks_of_one_answer_are_drawn_and_checked_once` |
| EditText | 按行替换已显示的回复文本 | `the_log_does_not_repeat_what_is_on_the_screen_but_every_change` |
| MoveMark | 更新标注位置，保留本次修改的记录 | `the_log_does_not_repeat_what_is_on_the_screen_but_every_change` |
| Erase | 擦去指定标注，不产生桌面输入 | `wiping_and_showing_again_need_no_look_at_the_screen` |
| Restyle | 改颜色、底板和大小，区分相同样式与目标缺失 | `looks_can_change_and_stay_readable` |
| ShowAgain | 恢复已擦去的提示 | `wiping_and_showing_again_need_no_look_at_the_screen` |
| Done | 输入完成后结束当前任务 | `done_after_typing_ends_the_task` |

## 共用的取消和错误路径

* `mac_all_31_upstream_actions_parse_and_have_distinct_variants` 覆盖真实解析入口、互不重复的 31 个变体和动作说明。动作表顺序与 Rust 枚举一致。
* `mac_all_31_actions_are_ignored_after_stop_even_as_partial_model_output` 逐项注入停止后迟到的半成品和最终回复，检查无输入、无确认、无新标注、无新增步骤、无换屏。
* `mac_late_first_step_cannot_reacquire_the_desktop_after_takeover` 覆盖用户接管事件与第一个模型动作先后到达的两种顺序。
* `mac_protected_window_stops_work_and_discards_pending_input` 检查系统拒绝操作后立即停止，丢弃队列中和随后到达的输入。
* `mac_model_cannot_approve_a_different_action` 检查模型无法替用户确认其他动作。程序无法判断所有通用点击的业务后果。

用 `python3 scripts/verify-actions.py <测试目录>` 从同一次构建的用例清单与结果中检查覆盖关系。硬件、合成输入和模型层面的验收范围另见[验证记录](macOS-verification.md)。
