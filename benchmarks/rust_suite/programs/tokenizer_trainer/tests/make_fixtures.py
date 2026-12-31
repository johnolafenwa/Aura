#!/usr/bin/env python3
"""Writes the tokenizer files that load.script reads: one good file in each
accepted form, and one for each check of SPEC.md section 9 that fails."""
import copy
import json
import pathlib

HERE = pathlib.Path(__file__).resolve().parent
PATTERN = ("'(?:s|t|re|ve|m|ll|d)| ?[A-Za-z\\x{80}-\\x{10FFFF}]+| ?[0-9]+| ?[^ \\nA-Za-z0-9\\x{80}-\\x{10FFFF}]+"
           "|[ \\n]+(?![^ \\n])|[ \\n]+")


def byte_chars():
    keep = list(range(0x21, 0x7F)) + list(range(0xA1, 0xAD)) + list(range(0xAE, 0x100))
    chars, moved = {}, 0
    for byte in range(256):
        if byte in keep:
            chars[byte] = chr(byte)
        else:
            chars[byte] = chr(0x100 + moved)
            moved += 1
    return chars


CHARS = byte_chars()


def base():
    """Two special tokens, the bytes in reverse order, and three merges."""
    vocab = {'<s>': 0, '</s>': 1}
    for byte in reversed(range(256)):
        vocab[CHARS[byte]] = len(vocab)
    merges = [['a', 'b'], ['ab', 'c'], ['Ġ', 'abc']]
    for left, right in merges:
        vocab[left + right] = len(vocab)
    added = [{'id': 0, 'content': '<s>', 'single_word': False, 'lstrip': False, 'rstrip': False,
              'normalized': False, 'special': True},
             {'id': 1, 'content': '</s>', 'single_word': False, 'lstrip': False, 'rstrip': False,
              'normalized': False, 'special': True}]
    return {
        'version': '1.0', 'truncation': None, 'padding': None, 'added_tokens': added, 'normalizer': None,
        'pre_tokenizer': {'type': 'Sequence', 'pretokenizers': [
            {'type': 'Split', 'pattern': {'Regex': PATTERN}, 'behavior': 'Isolated', 'invert': False},
            {'type': 'ByteLevel', 'add_prefix_space': False, 'trim_offsets': False, 'use_regex': False}]},
        'post_processor': None,
        'decoder': {'type': 'ByteLevel', 'add_prefix_space': False, 'trim_offsets': False, 'use_regex': False},
        'model': {'type': 'BPE', 'dropout': None, 'unk_token': None, 'continuing_subword_prefix': None,
                  'end_of_word_suffix': None, 'fuse_unk': False, 'byte_fallback': False, 'ignore_merges': False,
                  'vocab': vocab, 'merges': merges},
    }


def changed(change):
    value = base()
    change(value)
    return value


def setter(path, item):
    def change(value):
        for key in path[:-1]:
            value = value[key]
        if item is DELETE:
            del value[path[-1]]
        else:
            value[path[-1]] = item
    return change


DELETE = object()


def version_two(value):
    """The form that `tokenizers` 1.0 saves."""
    value['version'] = '2.0'
    value['pre_tokenizer']['pretokenizers'] = [
        {'behavior': 'Isolated', 'invert': False, 'pattern': {'Regex': {'pattern': PATTERN, 'syntax': 'oniguruma'}},
         'type': 'Split'}]
    value['model']['byte_level'] = True
    value['model']['merges'] = [' '.join(pair) for pair in value['model']['merges']]
    del value['truncation']
    del value['padding']


def gap(value):
    vocab = value['model']['vocab']
    vocab['abc'] = 999


def drop_byte(value):
    vocab = value['model']['vocab']
    del vocab['a']
    for key in vocab:
        if vocab[key] > 0 and key not in ('<s>', '</s>'):
            pass
    ordered = sorted(vocab, key=vocab.get)
    value['model']['vocab'] = {key: place for place, key in enumerate(ordered)}
    value['model']['merges'] = []
    value['added_tokens'][1]['id'] = 1


def strange_key(value):
    vocab = value['model']['vocab']
    vocab['a b'] = vocab.pop('abc')
    value['model']['merges'] = [['a', 'b']]


FILES = {
    'good': base(),
    'good_two': changed(version_two),
    'good_no_added': changed(lambda v: (v.pop('added_tokens'), v['model']['vocab'].update(
        {'<s>': v['model']['vocab'].pop('<s>'), '</s>': v['model']['vocab'].pop('</s>')}))),
    'no_model': changed(setter(['model'], DELETE)),
    'model_list': changed(setter(['model'], [])),
    'no_type': changed(setter(['model', 'type'], DELETE)),
    'wordpiece': changed(setter(['model', 'type'], 'WordPiece')),
    'dropout': changed(setter(['model', 'dropout'], 0.1)),
    'prefix': changed(setter(['model', 'continuing_subword_prefix'], '##')),
    'empty_prefix': changed(setter(['model', 'continuing_subword_prefix'], '')),
    'byte_fallback': changed(setter(['model', 'byte_fallback'], True)),
    'normalizer': changed(setter(['normalizer'], {'type': 'NFC'})),
    'post_processor': changed(setter(['post_processor'], {'type': 'ByteLevel'})),
    'other_pattern': changed(setter(['pre_tokenizer', 'pretokenizers', 0, 'pattern', 'Regex'], '\\s+')),
    'byte_level_only': changed(setter(['pre_tokenizer'], {'type': 'ByteLevel', 'add_prefix_space': False,
                                                           'use_regex': True})),
    'split_only': changed(lambda v: v['pre_tokenizer']['pretokenizers'].pop()),
    'prefix_space': changed(setter(['pre_tokenizer', 'pretokenizers', 1, 'add_prefix_space'], True)),
    'no_decoder': changed(setter(['decoder'], None)),
    'gap': changed(gap),
    'id_text': changed(setter(['model', 'vocab', 'abc'], '260')),
    'id_float': changed(setter(['model', 'vocab', 'abc'], 260.5)),
    'not_special': changed(setter(['added_tokens', 1, 'special'], False)),
    'lstrip': changed(setter(['added_tokens', 1, 'lstrip'], True)),
    'cls': changed(lambda v: (v['added_tokens'][1].update({'content': '[CLS]'}),
                              v['model']['vocab'].update({'[CLS]': v['model']['vocab'].pop('</s>')}))),
    'added_id': changed(setter(['added_tokens', 1, 'id'], 0)),
    'added_no_id': changed(setter(['added_tokens', 1, 'id'], DELETE)),
    # An integer that fits no machine word is still an integer.
    'added_huge_id': changed(setter(['added_tokens', 1, 'id'], 10 ** 30)),
    'added_huge_id_lstrip': changed(lambda v: v['added_tokens'][1].update({'id': 10 ** 30, 'lstrip': True})),
    'added_twice': changed(lambda v: v['added_tokens'].append(copy.deepcopy(v['added_tokens'][1]))),
    'missing_byte': changed(drop_byte),
    'strange_key': changed(strange_key),
    'merge_three': changed(setter(['model', 'merges', 1], 'ab c d')),
    'merge_one': changed(setter(['model', 'merges', 1], ['ab'])),
    'merge_unknown': changed(setter(['model', 'merges', 1], ['ab', 'cd'])),
    'merge_special': changed(setter(['model', 'merges', 1], ['<s>', 'c'])),
    'merge_twice': changed(lambda v: v['model']['merges'].append(['a', 'b'])),
    'merges_missing': changed(setter(['model', 'merges'], DELETE)),
}


def main():
    for name, value in FILES.items():
        (HERE / f'load_{name}.json').write_text(json.dumps(value, ensure_ascii=False) + '\n')
    (HERE / 'load_not_utf8.json').write_bytes(b'{"model": "\xff"}\n')
    (HERE / 'load_trailing.json').write_text(json.dumps(base()) + ' x\n')
    (HERE / 'load_root_list.json').write_text('[]\n')
    # 64 levels: the root, the model and 62 arrays; then one more.
    (HERE / 'load_deep.json').write_text('{"model": {"type": "Unigram", "x": ' + '[' * 62 + ']' * 62 + '}}\n')
    (HERE / 'load_deeper.json').write_text('{"model": {"type": "Unigram", "x": ' + '[' * 63 + ']' * 63 + '}}\n')
    good = json.dumps(base())
    (HERE / 'load_duplicate_key.json').write_text(good[:-1] + ', "model": {"type": "Unigram"}}\n')


main()
