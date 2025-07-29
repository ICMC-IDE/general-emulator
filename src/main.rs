use std::{collections::HashMap, io, vec};

#[derive(serde_derive::Deserialize, Debug)]
struct DeviceSpec {
    total_bits: u64,
    initial_value: Option<u64>,
    read_hook: Option<String>,
    write_hook: Option<String>,
    initializer_hook: Option<String>,
}

#[derive(serde_derive::Deserialize, Debug)]
enum ArgumentKind {
    Register,
    Immediate,
    Memory,
}

#[derive(serde_derive::Deserialize, Debug)]
struct InstructionArgumentSpec {
    kind: ArgumentKind,
    mask: String,
    converter: Option<String>,
}

#[derive(serde_derive::Deserialize, Debug)]
struct InstructionSpec {
    opcode: String,
    arguments: Option<HashMap<String, InstructionArgumentSpec>>,
    executor: String,
}

#[derive(serde_derive::Deserialize, Debug)]
struct InstructionGroupSpec {
    opcode: Option<String>,
    subopcode_mask: String,
    arguments: Option<HashMap<String, InstructionArgumentSpec>>,
    instructions: Option<HashMap<String, InstructionSpec>>,
    subgroups: Option<HashMap<String, InstructionGroupSpec>>,
}

#[derive(serde_derive::Deserialize, Debug)]
struct ArchSpec {
    name: String,
    spec_config: HashMap<String, toml::Value>,
    registers: HashMap<String, DeviceSpec>,
    memory: DeviceSpec,
    extra_hardware: Option<HashMap<String, DeviceSpec>>,
    main_instruction_group: InstructionGroupSpec,
}

type RegInitHookFn = Box<dyn Fn(&ArchSpec) -> u64>;
type RegReadHookFn = Box<dyn Fn(&Emulator) -> u64>;
type RegWriteHookFn = Box<dyn Fn(&mut Emulator, u64)>;

type DeviceInitHookFn = Box<dyn Fn(&ArchSpec) -> Box<[u8]>>;
type DeviceReadHookFn = Box<dyn Fn(&Emulator, u64) -> u8>;
type DeviceWriteHookFn = Box<dyn Fn(&mut Emulator, u64, Vec<u8>)>;

type ArgumentConverterFn = Box<dyn Fn(&Emulator, u64) -> Result<u64, std::io::Error>>;
type ExecutorHookFn = Box<dyn Fn(&mut Emulator, u64) -> Result<(), std::io::Error>>;

fn validate_register_initializer(
    name: &String,
    spec: &mut DeviceSpec,
    init_hooks: &mut HashMap<String, RegInitHookFn>,
) -> Result<(), std::io::Error> {
    if let Some(initializer_hook) = &spec.initializer_hook {
        if !init_hooks.contains_key(initializer_hook) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Register initializer hook '{}' referenced but no definition found",
                    initializer_hook
                ),
            ));
        };

        if spec.initial_value.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Register specification cannot have both an initializer hook and an initial value",
            ));
        };
    } else {
        let initial_value = spec.initial_value.unwrap_or(0);

        if initial_value > (1 << spec.total_bits) - 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Initial value '{}' exceeds bit width of {}",
                    initial_value, spec.total_bits
                ),
            ));
        }

        let hook: RegInitHookFn = {
            let initial_value = initial_value;
            Box::new(move |_| initial_value)
        };

        init_hooks.insert(
            format!("register_initializer_hook_{}", name).to_string(),
            hook,
        );
        spec.initializer_hook = Some(format!("register_initializer_hook_{}", name));
    }

    return Ok(());
}

fn validate_register_reader(
    name: &String,
    spec: &mut DeviceSpec,
    read_hooks: &mut HashMap<String, RegReadHookFn>,
) -> Result<(), std::io::Error> {
    if let Some(reader_hook) = &spec.read_hook {
        if !read_hooks.contains_key(reader_hook) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Register read hook '{}' referenced but no definition found",
                    reader_hook
                ),
            ));
        }
        return Ok(());
    }

    let hook: RegReadHookFn = {
        let register = name.clone();
        Box::new(move |emulator: &Emulator| *emulator.registers.get(&register).unwrap())
    };

    read_hooks.insert(format!("register_read_hook_{}", name), hook);
    spec.read_hook = Some(format!("register_read_hook_{}", name));

    Ok(())
}

fn validate_register_writer(
    name: &String,
    spec: &mut DeviceSpec,
    write_hooks: &mut HashMap<String, RegWriteHookFn>,
) -> Result<(), std::io::Error> {
    if let Some(writer_hook) = &spec.write_hook {
        if !write_hooks.contains_key(writer_hook) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Register write hook '{}' referenced but no definition found",
                    writer_hook
                ),
            ));
        }
        return Ok(());
    }

    let hook: RegWriteHookFn = {
        let register = name.clone();
        Box::new(move |emulator: &mut Emulator, value| {
            let v = emulator.registers.get_mut(&register).unwrap();
            *v = value;
        })
    };

    write_hooks.insert(format!("register_write_hook_{}", name), hook);
    spec.write_hook = Some(format!("register_write_hook_{}", name));

    Ok(())
}

fn validate_device_initializer(
    name: &String,
    spec: &mut DeviceSpec,
    init_hooks: &mut HashMap<String, DeviceInitHookFn>,
) -> Result<(), std::io::Error> {
    if let Some(initializer_hook) = &spec.initializer_hook {
        if !init_hooks.contains_key(initializer_hook) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Device initializer hook '{}' referenced but no definition found",
                    initializer_hook
                ),
            ));
        }
        return Ok(());
    }

    let hook: DeviceInitHookFn = {
        let total_bits = spec.total_bits;
        Box::new(move |_| {
            let initial_value = vec![0u8; (total_bits / 8) as usize];
            return initial_value.into_boxed_slice();
        })
    };

    init_hooks.insert(format!("device_initializer_hook_{}", name), hook);
    spec.initializer_hook = Some(format!("device_initializer_hook_{}", name));

    Ok(())
}

fn validate_device_reader(
    name: &String,
    spec: &mut DeviceSpec,
    read_hooks: &mut HashMap<String, DeviceReadHookFn>,
) -> Result<(), std::io::Error> {
    if let Some(reader_hook) = &spec.read_hook {
        if !read_hooks.contains_key(reader_hook) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Device read hook '{}' referenced but no definition found",
                    reader_hook
                ),
            ));
        }
        return Ok(());
    }

    let hook: DeviceReadHookFn = {
        let device = name.clone();
        Box::new(move |emulator: &Emulator, address: u64| {
            if device == "memory" {
                emulator.memory[address as usize]
            } else {
                emulator.extra_hardware.get(&device).unwrap()[address as usize]
            }
        })
    };

    read_hooks.insert(format!("device_read_hook_{}", name), hook);
    spec.read_hook = Some(format!("device_read_hook_{}", name));

    Ok(())
}

fn validate_device_writer(
    name: &String,
    spec: &mut DeviceSpec,
    write_hooks: &mut HashMap<String, DeviceWriteHookFn>,
) -> Result<(), std::io::Error> {
    if let Some(writer_hook) = &spec.write_hook {
        if !write_hooks.contains_key(writer_hook) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Device write hook '{}' referenced but no definition found",
                    writer_hook
                ),
            ));
        }
        return Ok(());
    }

    let hook: DeviceWriteHookFn = {
        let device = name.clone();
        Box::new(
            move |emulator: &mut Emulator, address: u64, value: Vec<u8>| {
                if device == "memory" {
                    emulator.memory[address as usize..address as usize + value.len()]
                        .copy_from_slice(&value);
                } else {
                    emulator.extra_hardware.get_mut(&device).unwrap()
                        [address as usize..address as usize + value.len()]
                        .copy_from_slice(&value);
                }
            },
        )
    };

    write_hooks.insert(format!("device_write_hook_{}", name), hook);
    spec.write_hook = Some(format!("device_write_hook_{}", name));

    Ok(())
}

fn validate_opcode(opcode: &String) -> Result<(), io::Error> {
    if !opcode.chars().all(|c| c == '0' || c == '1' || c == 'd') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Invalid opcode '{}'", opcode),
        ));
    }
    Ok(())
}

fn validate_argument(
    arg_spec: &mut InstructionArgumentSpec,
    function_hooks: &mut EmulatorHooks,
) -> Result<(), io::Error> {
    validate_opcode(&arg_spec.mask)?;

    if let Some(converter) = &arg_spec.converter {
        if !function_hooks.converters.contains_key(converter) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Argument converter '{}' referenced but no definition found",
                    converter
                ),
            ));
        }
        return Ok(());
    }

    arg_spec.converter = Some(
        match arg_spec.kind {
            ArgumentKind::Register => "default_register_converter",
            ArgumentKind::Immediate => "default_immediate_converter",
            ArgumentKind::Memory => "default_memory_converter",
        }
        .to_string(),
    );

    Ok(())
}

fn validate_instructions(
    instruction: &mut InstructionSpec,
    function_hooks: &mut EmulatorHooks,
) -> Result<(), io::Error> {
    validate_opcode(&instruction.opcode)?;

    if !function_hooks.executors.contains_key(&instruction.executor) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "Executor '{}' referenced but no definition found",
                &instruction.executor
            ),
        ));
    }

    if let Some(args) = &mut instruction.arguments {
        for (_, arg_spec) in args {
            validate_argument(arg_spec, function_hooks)?
        }
    }

    Ok(())
}

fn validate_instruction_groups(
    main_group: &mut InstructionGroupSpec,
    function_hooks: &mut EmulatorHooks,
) -> Result<(), std::io::Error> {
    if let Some(op) = &main_group.opcode {
        validate_opcode(op)?
    }

    validate_opcode(&main_group.subopcode_mask)?;

    if let Some(arguments) = &mut main_group.arguments {
        for (_, arg_spec) in arguments {
            validate_argument(arg_spec, function_hooks)?;
        }
    }

    if let Some(instructions) = &mut main_group.instructions {
        for (_, instruction) in instructions {
            validate_instructions(instruction, function_hooks)?;
        }
    }

    if let Some(subgroups) = &mut main_group.subgroups {
        for (_, group) in subgroups {
            validate_instruction_groups(group, function_hooks)?
        }
    }

    Ok(())
}

struct EmulatorHooks {
    register_initializers: HashMap<String, RegInitHookFn>,
    register_readers: HashMap<String, RegReadHookFn>,
    register_writers: HashMap<String, RegWriteHookFn>,
    device_initializers: HashMap<String, DeviceInitHookFn>,
    device_readers: HashMap<String, DeviceReadHookFn>,
    device_writers: HashMap<String, DeviceWriteHookFn>,
    converters: HashMap<String, ArgumentConverterFn>,
    executors: HashMap<String, ExecutorHookFn>,
}

fn read_architecture(
    file_path: &str,
    function_hooks: &mut EmulatorHooks,
) -> Result<ArchSpec, std::io::Error> {
    let content = std::fs::read_to_string(file_path)?;

    let mut arch = toml::from_str::<ArchSpec>(&content)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    for (name, spec) in &mut arch.registers {
        validate_register_initializer(name, spec, &mut function_hooks.register_initializers)?;
        validate_register_reader(name, spec, &mut function_hooks.register_readers)?;
        validate_register_writer(name, spec, &mut function_hooks.register_writers)?;
    }

    validate_device_initializer(
        &"memory".to_string(),
        &mut arch.memory,
        &mut function_hooks.device_initializers,
    )?;
    validate_device_reader(
        &"memory".to_string(),
        &mut arch.memory,
        &mut function_hooks.device_readers,
    )?;
    validate_device_writer(
        &"memory".to_string(),
        &mut arch.memory,
        &mut function_hooks.device_writers,
    )?;

    for (name, spec) in arch.extra_hardware.as_mut().unwrap() {
        validate_device_initializer(name, spec, &mut function_hooks.device_initializers)?;
        validate_device_reader(name, spec, &mut function_hooks.device_readers)?;
        validate_device_writer(name, spec, &mut function_hooks.device_writers)?;
    }

    if let Some(pc_reg) = arch
        .spec_config
        .get("program_counter_register")
        .and_then(|v| v.as_str())
    {
        if !arch.registers.contains_key(pc_reg) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Program counter register '{}' not found in architecture registers",
                    pc_reg
                ),
            ));
        }
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Program counter register not specified in architecture configuration",
        ));
    }

    validate_instruction_groups(&mut arch.main_instruction_group, function_hooks)?;

    function_hooks.converters.insert(
        "default_register_converter".to_string(),
        Box::new(|_emulator, value| Ok(value)),
    );
    function_hooks.converters.insert(
        "default_immediate_converter".to_string(),
        Box::new(|_emulator, value| Ok(value)),
    );
    function_hooks.converters.insert(
        "default_memory_converter".to_string(),
        Box::new(|_emulator, value| Ok(value)),
    );

    Ok(arch)
}

struct Emulator<'a> {
    arch: ArchSpec,
    registers: HashMap<String, u64>,
    memory: Box<[u8]>,
    extra_hardware: HashMap<String, Box<[u8]>>,
    hooks: &'a EmulatorHooks,
}

fn create_emulator<'a>(
    file: &str,
    function_hooks: &'a mut EmulatorHooks,
) -> Result<Emulator<'a>, std::io::Error> {
    let arch = read_architecture(file, function_hooks)?;

    let mut registers = HashMap::new();

    for (name, spec) in &arch.registers {
        let init_hook_name = spec.initializer_hook.as_ref().unwrap();

        let initializer_hook_fn = function_hooks
            .register_initializers
            .get(init_hook_name)
            .unwrap();

        let initial_value = initializer_hook_fn(&arch);

        registers.insert(name.clone(), initial_value);
    }

    let init_hook_name = arch.memory.initializer_hook.as_ref().unwrap();

    let initializer_hook_fn = function_hooks
        .device_initializers
        .get(init_hook_name)
        .unwrap();

    let memory = initializer_hook_fn(&arch);

    let mut extra_hardware = HashMap::new();

    if let Some(extra_hardware_spec) = &arch.extra_hardware {
        for (name, spec) in extra_hardware_spec {
            let init_hook_name = spec.initializer_hook.as_ref().unwrap();

            let initializer_hook_fn = function_hooks
                .device_initializers
                .get(init_hook_name)
                .unwrap();

            let initial_value = initializer_hook_fn(&arch);

            extra_hardware.insert(name.clone(), initial_value);
        }
    }

    let emulator = Emulator {
        arch: arch,
        registers: registers,
        memory: memory,
        extra_hardware: extra_hardware,
        hooks: function_hooks,
    };

    Ok(emulator)
}

fn read_register(emulator: &Emulator, register_name: &str) -> Result<u64, std::io::Error> {
    let r = emulator.arch.registers.get(register_name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Register '{}' not found in architecture", register_name),
        )
    })?;

    Ok(emulator
        .hooks
        .register_readers
        .get(r.read_hook.as_ref().unwrap())
        .unwrap()(emulator))
}

fn write_register(
    emulator: &mut Emulator,
    register_name: &str,
    value: u64,
) -> Result<(), std::io::Error> {
    let r = emulator.arch.registers.get(register_name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Register '{}' not found in architecture", register_name),
        )
    })?;

    let write_hook_name = r.write_hook.as_ref().unwrap().clone();

    let write_hook = emulator
        .hooks
        .register_writers
        .get(&write_hook_name)
        .unwrap();

    write_hook(emulator, value);

    Ok(())
}

fn read_memory(emulator: &Emulator, address: u64, bits: usize) -> Result<u64, std::io::Error> {
    if address as usize + bits / 8 > emulator.memory.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Memory read out of bounds",
        ));
    }

    let read_hook = emulator.arch.memory.read_hook.as_ref().unwrap();

    let read_fn = emulator.hooks.device_readers.get(read_hook).unwrap();

    let mut value = 0u64;
    for i in 0..(bits / 8) {
        value |= (read_fn(emulator, address + i as u64) as u64) << (8 * i);
    }
    Ok(value)
}

fn find_matching_executor(
    instruction_group: &InstructionGroupSpec,
    value: u64,
) -> Option<String> {
    let i = instruction_group
        .instructions
        .as_ref()?
        .iter()
        .find_map(|(_, instruction)| {
            let opcode = u64::from_str_radix(&instruction.opcode, 2).unwrap();
            let mask = u64::from_str_radix(&instruction_group.subopcode_mask, 2).unwrap();

            if (value & mask) == opcode {
                Some(instruction.executor.clone())
            } else {
                None
            }
        });

    if i.is_some() {
        return i;
    }

    if let Some(subgroups) = &instruction_group.subgroups {
        for (_, subgroup) in subgroups {
            if let Some(executor) = find_matching_executor(subgroup, value) {
                return Some(executor);
            }
        }
    }

    None

}


fn execute_instruction_memory(
    e: &mut Emulator,
    executor: String,
    value: u64,
) -> Result<u64, std::io::Error> {
    let executor_fn = e.hooks.executors.get(&executor).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Executor '{}' not found", executor),
        )
    })?;

    executor_fn(e, value)?;

    Ok(4) // Assuming each instruction is 4 bytes for simplicity
}

fn execute_instruction_pc(e: &mut Emulator, pc: u64) -> Result<u64, std::io::Error> {
    let instruction_group = &e.arch.main_instruction_group;

    let bits = instruction_group.subopcode_mask.chars().count();

    let value = read_memory(e, pc, bits)?;

    if let Some(executor) = find_matching_executor(instruction_group, value) {
        return execute_instruction_memory(e, executor, value);
    }

    return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("No matching instruction found for value: {}", value),
    ));
}

fn emulate(e: &mut Emulator) -> Result<(), std::io::Error> {
    let pc_reg = e
        .arch
        .spec_config
        .get("program_counter_register")
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();

    loop {
        let pc = read_register(e, &pc_reg)?;

        let bytes_read = execute_instruction_pc(e, pc)?;

        write_register(e, &pc_reg, pc + bytes_read)?;
    }
}

fn main() -> std::io::Result<()> {
    let file_path = "arch.toml";

    let mut function_hooks: EmulatorHooks = EmulatorHooks {
        register_initializers: HashMap::new(),
        register_readers: HashMap::new(),
        register_writers: HashMap::new(),
        device_initializers: HashMap::new(),
        device_readers: HashMap::new(),
        device_writers: HashMap::new(),
        converters: HashMap::new(),
        executors: HashMap::new(),
    };

    function_hooks.device_readers.insert(
        "ioserial_read".to_string(),
        Box::new(|_emulator, _address| 0),
    );

    function_hooks.device_writers.insert(
        "ioserial_write".to_string(),
        Box::new(|_emulator, _address, _value| ()),
    );

    function_hooks.executors.insert(
        "exec_dec".to_string(),
        Box::new(|_emulator, _value| Ok(())),
    );

    function_hooks.executors.insert(
        "exec_inc".to_string(),
        Box::new(|_emulator, _value| Ok(())),
    );

    let mut emulator = create_emulator(file_path, &mut function_hooks)?;

    println!(
        "Emulator created successfully with architecture: {}",
        emulator.arch.name
    );

    emulate(&mut emulator)?;

    Ok(())
}
